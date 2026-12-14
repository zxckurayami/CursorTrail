#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod platform;
mod preview_motion;
mod renderer;
mod settings;
mod tray_popup;
mod ui;
mod ui_motion;
mod updater;

use anyhow::{Context, Result};
use eframe::egui;
use settings::Settings;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
        System::Threading::CreateMutexW,
    },
    core::w,
};

pub struct Shared {
    pub settings: Settings,
    pub revision: u64,
    pub quit: bool,
    pub open_settings: bool,
    pub error: Option<String>,
    pub renderer_status: String,
    pub ui_context: Option<egui::Context>,
    pub ui_hwnd: isize,
    updates: ui::UpdatePanel,
}

impl Shared {
    fn poll_updates(&mut self) {
        self.quit |= self.updates.poll();
    }
}

fn settings_location(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
        .join("CursorTrail")
        .join("settings.json");
    if local.exists() {
        return local;
    }
    let beside_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("settings.json")));
    let candidates = beside_exe.into_iter().chain(
        std::env::current_dir()
            .ok()
            .map(|p| p.join("settings.json")),
    );
    for source in candidates {
        if source.is_file() {
            // Import without modifying the Python version's original settings.
            if let Ok(settings) = Settings::load(&source)
                && settings.save(&local).is_ok()
            {
                return local;
            }
        }
    }
    local
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|s| s == "--help" || s == "-h") {
        println!(
            "Cursor Trail {}\n  --settings                Open settings\n  --settings-path <path>    Use a specific settings file\n  --smoke-test              Check GPU composition, then exit\n  --quit-after <seconds>    Exit automatically (for diagnostics)",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    if args.iter().any(|s| s == "--smoke-test") {
        return renderer::smoke_test();
    }
    let explicit = args
        .windows(2)
        .find(|a| a[0] == "--settings-path")
        .map(|a| PathBuf::from(&a[1]));
    // Separate diagnostic profiles can run alongside the installed app.
    let instance_name = if explicit.is_some() {
        format!("Local\\CursorTrail.Diagnostic.{}", std::process::id())
    } else {
        "Local\\CursorTrail.Native.2".into()
    };
    let name: Vec<u16> = instance_name.encode_utf16().chain(Some(0)).collect();
    let mutex = unsafe { CreateMutexW(None, false, windows::core::PCWSTR(name.as_ptr()))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        platform::open_existing();
        unsafe {
            let _ = CloseHandle(mutex);
        }
        return Ok(());
    }
    let path = settings_location(explicit);
    let (settings, error) = if path.exists() {
        match Settings::load(&path) {
            Ok(s) => (s, None),
            Err(e) => (
                Settings::default(),
                Some(format!(
                    "Settings could not be loaded: {e:#}. The original file has been preserved."
                )),
            ),
        }
    } else {
        (Settings::default(), None)
    };
    let show_settings = args.iter().any(|s| s == "--settings") || error.is_some();
    let shared = Arc::new(Mutex::new(Shared {
        settings,
        revision: 1,
        quit: false,
        open_settings: show_settings,
        error,
        renderer_status: String::new(),
        ui_context: None,
        ui_hwnd: 0,
        updates: Default::default(),
    }));
    let render_state = shared.clone();
    let render_thread = std::thread::Builder::new()
        .name("cursor-render".into())
        .spawn(move || {
            if let Err(e) = renderer::run(render_state.clone()) {
                let mut state = render_state.lock().unwrap_or_else(|e| e.into_inner());
                state.error = Some(format!("Renderer: {e:#}"));
                state.renderer_status = "Unavailable".into();
                state.open_settings = true;
            }
        })?;
    let tray_state = shared.clone();
    let tray_thread = std::thread::Builder::new()
        .name("cursor-tray".into())
        .spawn(move || {
            if let Err(e) = platform::run_tray(tray_state.clone()) {
                let mut state = tray_state.lock().unwrap_or_else(|e| e.into_inner());
                state.error = Some(format!("System tray: {e:#}"));
                state.open_settings = true;
            }
        })?;
    if let Some(seconds) = args
        .windows(2)
        .find(|a| a[0] == "--quit-after")
        .and_then(|a| a[1].parse::<u64>().ok())
    {
        let timed = shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            timed.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
        });
    }
    let mut outcome = Ok(());
    loop {
        let (quit, open) = {
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            state.poll_updates();
            (state.quit, state.open_settings)
        };
        if quit {
            break;
        }
        if !open {
            std::thread::sleep(Duration::from_millis(25));
            continue;
        }
        // No settings HWND, OpenGL context, font atlas or UI textures in background mode.
        // eframe caches/reuses its event loop and releases each closed window's renderer.
        let icon_image =
            image::load_from_memory(include_bytes!("../assets/cursortrail-logo-ios-256.png"))?
                .into_rgba8();
        let icon = egui::IconData {
            width: icon_image.width(),
            height: icon_image.height(),
            rgba: icon_image.into_raw(),
        };
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Cursor Trail")
                .with_app_id("CursorTrail")
                .with_inner_size([1040.0, 760.0])
                .with_min_inner_size([700.0, 560.0])
                .with_decorations(false)
                .with_transparent(true)
                .with_visible(true)
                .with_icon(icon),
            renderer: eframe::Renderer::Glow,
            centered: true,
            persist_window: false,
            run_and_return: true,
            ..Default::default()
        };
        let app_shared = shared.clone();
        let app_path = path.clone();
        outcome = eframe::run_native(
            "Cursor Trail",
            options,
            Box::new(move |cc| Ok(Box::new(ui::SettingsApp::new(cc, app_shared, app_path)))),
        )
        .map_err(|e| anyhow::anyhow!("Settings window: {e}"));
        {
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            state.ui_context = None;
            state.ui_hwnd = 0;
        }
        if outcome.is_err() {
            break;
        }
    }
    shared.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
    let _ = render_thread.join();
    let _ = tray_thread.join();
    unsafe {
        let _ = CloseHandle(mutex);
    }
    outcome
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        log_error(&format!("Panic: {info}"));
    }));
    if let Err(error) = run().context("Cursor Trail could not start") {
        let message = format!("{error:#}");
        log_error(&message);
        if std::env::args().any(|a| a == "--smoke-test") {
            std::process::exit(1);
        }
        let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                windows::core::PCWSTR(message.as_ptr()),
                w!("Cursor Trail"),
                windows::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

fn log_error(message: &str) {
    use std::io::Write;
    eprintln!("{message}");
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        let dir = PathBuf::from(base).join("CursorTrail");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("error.log"))
        {
            let _ = writeln!(file, "{:?}: {message}", std::time::SystemTime::now());
        }
    }
}
