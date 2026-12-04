use crate::Shared;
use anyhow::{Context, Result, bail};
use std::{
    cell::RefCell,
    ffi::c_void,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::*, Registry::*},
        UI::{Controls::MARGINS, HiDpi::GetDpiForWindow, Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Interface, PCWSTR, s, w},
};

const TRAY_MESSAGE: u32 = WM_APP + 10;
const OPEN_MESSAGE: u32 = WM_APP + 11;
thread_local! { static TRAY_STATE: RefCell<Option<Arc<Mutex<Shared>>>> = const { RefCell::new(None) }; }

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub fn system_dark() -> bool {
    let mut light = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut light as *mut u32).cast()),
            Some(&mut size),
        );
    }
    light == 0
}

fn transparency_enabled() -> bool {
    let mut enabled = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut enabled as *mut u32).cast()),
            Some(&mut size),
        );
    }
    enabled != 0
}

unsafe extern "system" fn settings_frame(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if message == WM_STYLECHANGING && wp.0 as isize == GWL_STYLE.0 as isize {
            let style = &mut *(lp.0 as *mut STYLESTRUCT);
            style.styleNew = (style.styleNew | (WS_CAPTION | WS_THICKFRAME).0)
                & !(WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX).0;
        }
        if message == WM_NCCALCSIZE && wp.0 != 0 {
            if IsZoomed(hwnd).as_bool() {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    (*(lp.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0] = info.rcWork;
                }
            }
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, message, wp, lp)
    }
}

pub fn set_window_icons(raw: isize) {
    unsafe {
        let hwnd = HWND(raw as *mut c_void);
        let dpi = GetDpiForWindow(hwnd);
        if let Ok(module) = GetModuleHandleW(None) {
            for (kind, metric) in [
                (
                    ICON_SMALL,
                    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, dpi),
                ),
                (
                    ICON_BIG,
                    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXICON, dpi),
                ),
            ] {
                if let Ok(icon) = LoadImageW(
                    Some(HINSTANCE(module.0)),
                    PCWSTR(std::ptr::without_provenance(1)),
                    IMAGE_ICON,
                    metric,
                    metric,
                    LR_SHARED,
                ) {
                    SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(kind as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                }
            }
        }
    }
}

pub(crate) fn apply_popup_backdrop(raw: isize, dark: bool) -> Result<bool> {
    let enabled = transparency_enabled();
    let result = apply_backdrop(raw, dark);
    unsafe {
        // A full-client popup has no visible title bar. Prevent DWM from drawing
        // its separate caption tint over the top of the Acrylic material.
        let no_caption = 0xfffffffeu32;
        let _ = DwmSetWindowAttribute(
            HWND(raw as *mut c_void),
            DWMWA_CAPTION_COLOR,
            (&no_caption as *const u32).cast(),
            4,
        );
        if enabled {
            // System Desktop Acrylic can choose an opaque fallback on inactive
            // windows. This flyout must never activate (the Shell overflow would
            // close), so use compositor Accent Acrylic for this HWND instead.
            // Neither path captures or polls the desktop.
            let hwnd = HWND(raw as *mut c_void);
            let none = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&none as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                4,
            );
            if apply_popup_acrylic(hwnd, dark).is_ok() {
                return Ok(true);
            }
            // If the compatibility entry point is unavailable, retain the
            // system material rather than leaving a fully transparent window.
            let acrylic = DWMSBT_TRANSIENTWINDOW;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&acrylic as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
                4,
            );
        }
    }
    result.map(|_| enabled)
}

unsafe fn apply_popup_acrylic(hwnd: HWND, dark: bool) -> Result<()> {
    #[repr(C)]
    struct Accent {
        state: i32,
        flags: i32,
        color: u32,
        animation: i32,
    }
    #[repr(C)]
    struct Attribute {
        attribute: i32,
        data: *mut c_void,
        size: usize,
    }
    type SetComposition = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;
    unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll"))?;
        let function = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))
            .context("Accent Acrylic is unavailable")?;
        let set: SetComposition = std::mem::transmute(function);
        let mut accent = Accent {
            state: 4,
            flags: 2,
            // AABBGGRR: enough tint for contrast, with live desktop color
            // remaining visible through the small translucent client tint.
            color: if dark { 0x701e1b19 } else { 0x50faf7f5 },
            animation: 0,
        };
        let mut attribute = Attribute {
            attribute: 19,
            data: (&mut accent as *mut Accent).cast(),
            size: std::mem::size_of::<Accent>(),
        };
        if !set(hwnd, &mut attribute).as_bool() {
            bail!("The compositor rejected Accent Acrylic");
        }
    }
    Ok(())
}

/// Applies real compositor blur to the settings HWND. No screenshots or desktop polling.
pub fn apply_backdrop(raw: isize, dark: bool) -> Result<String> {
    let hwnd = HWND(raw as *mut c_void);
    unsafe {
        let dark_value = i32::from(dark);
        // Keep the native frame so DWM clips both Acrylic and client content.
        // WM_NCCALCSIZE removes its visible caption without a binary HRGN mask.
        let _ = SetWindowSubclass(hwnd, Some(settings_frame), 0x435454, 0);
        SetWindowRgn(hwnd, None, false);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            (style | (WS_CAPTION | WS_THICKFRAME).0 as isize)
                & !((WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX).0 as isize),
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_value as *const i32).cast(),
            4,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            4,
        );
        let no_border = 0xfffffffeu32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&no_border as *const u32).cast(),
            4,
        );
        set_window_icons(raw);
        if !transparency_enabled() {
            return Ok("System transparency disabled".into());
        }
        let _ = DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            },
        );
        let acrylic = DWMSBT_TRANSIENTWINDOW;
        if DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&acrylic as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
            4,
        )
        .is_ok()
        {
            return Ok("Desktop Acrylic".into());
        }
        // Windows 10 compatibility path, resolved dynamically rather than assuming availability.
        #[repr(C)]
        struct Accent {
            state: i32,
            flags: i32,
            color: u32,
            animation: i32,
        }
        #[repr(C)]
        struct Attribute {
            attribute: i32,
            data: *mut c_void,
            size: usize,
        }
        type SetComposition = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;
        let user32 = GetModuleHandleW(w!("user32.dll"))?;
        if let Some(function) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
            let set: SetComposition = std::mem::transmute(function);
            let mut accent = Accent {
                state: 4,
                flags: 2,
                color: if dark { 0x991b1918 } else { 0x99f6f5f4 },
                animation: 0,
            };
            let mut attribute = Attribute {
                attribute: 19,
                data: (&mut accent as *mut Accent).cast(),
                size: std::mem::size_of::<Accent>(),
            };
            if set(hwnd, &mut attribute).as_bool() {
                return Ok("Acrylic (Windows 10)".into());
            }
        }
    }
    bail!("This Windows compositor does not support Acrylic")
}

fn startup_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft/Windows/Start Menu/Programs/Startup/CursorTrail.lnk"),
    )
}

pub fn is_autostart_enabled() -> bool {
    startup_path().is_some_and(|p| p.exists())
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let path = startup_path().context("Windows Startup folder was not found")?;
    if !enabled {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let target = wide(&exe.to_string_lossy());
    let directory = wide(&exe.parent().unwrap().to_string_lossy());
    let link_path = wide(&path.to_string_lossy());
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(PCWSTR(target.as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(directory.as_ptr()))?;
            link.SetIconLocation(PCWSTR(target.as_ptr()), 0)?;
            let persist: IPersistFile = link.cast()?;
            persist.Save(PCWSTR(link_path.as_ptr()), true)?;
            Ok(())
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

pub fn open_existing() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("CursorTrail.Tray.Native"), PCWSTR::null()) {
            let _ = PostMessageW(Some(hwnd), OPEN_MESSAGE, WPARAM(0), LPARAM(0));
        }
    }
}

fn request_open() {
    TRAY_STATE.with(|s| {
        if let Some(shared) = s.borrow().as_ref() {
            let (hwnd, context) = {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                state.open_settings = true;
                (state.ui_hwnd, state.ui_context.clone())
            };
            if hwnd != 0 {
                unsafe {
                    let hwnd = HWND(hwnd as *mut c_void);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            if let Some(context) = context {
                context.request_repaint();
            }
        }
    });
}

unsafe fn notification(hwnd: HWND, message: NOTIFY_ICON_MESSAGE) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_MESSAGE,
            ..Default::default()
        };
        let instance = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
        let size =
            windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd));
        data.hIcon = LoadImageW(
            instance,
            PCWSTR(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
        .map(|handle| HICON(handle.0))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default();
        let tip = wide("Cursor Trail");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(message, &data).as_bool()
    }
}

pub(crate) fn tray_action(command: usize) {
    match command {
        100 => request_open(),
        101 => {
            if let Err(error) = set_autostart(!is_autostart_enabled()) {
                TRAY_STATE.with(|s| {
                    if let Some(s) = s.borrow().as_ref() {
                        let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
                        s.error = Some(error.to_string());
                        s.open_settings = true;
                    }
                });
            }
        }
        102 => TRAY_STATE.with(|s| {
            if let Some(s) = s.borrow().as_ref() {
                s.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
            }
        }),
        _ => {}
    }
}

unsafe fn tray_menu(hwnd: HWND) {
    unsafe {
        let language = TRAY_STATE.with(|s| {
            s.borrow()
                .as_ref()
                .map(|s| {
                    s.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .settings
                        .language
                        .clone()
                })
                .unwrap_or_else(|| "en".into())
        });
        let translations: serde_json::Value =
            serde_json::from_str(include_str!("../localization.json")).unwrap_or_default();
        let text = |key: &str| wide(translations[&language][key].as_str().unwrap_or(key));
        let dark = TRAY_STATE.with(|s| {
            s.borrow()
                .as_ref()
                .map(|s| {
                    let s = s.lock().unwrap_or_else(|e| e.into_inner());
                    match s.settings.theme_mode.as_str() {
                        "system" => system_dark(),
                        "light" => false,
                        "dark" => true,
                        _ => s.settings.dark_theme_enabled,
                    }
                })
                .unwrap_or_else(system_dark)
        });
        let mut labels = ["settings", "autostart", "exit"].map(|key| {
            translations[&language][key]
                .as_str()
                .unwrap_or(key)
                .to_owned()
        });
        let checked = is_autostart_enabled();
        let status = match (language.as_str(), checked) {
            ("ru", true) => "вкл.",
            ("ru", false) => "выкл.",
            ("zh", true) => "开启",
            ("zh", false) => "关闭",
            ("ja", true) => "オン",
            ("ja", false) => "オフ",
            (_, true) => "on",
            (_, false) => "off",
        };
        labels[1] = format!("{}: {}", labels[1], status);
        if crate::tray_popup::show(hwnd, labels, checked, dark).is_ok() {
            return;
        }
        if let Ok(menu) = CreatePopupMenu() {
            let _ = AppendMenuW(menu, MF_STRING, 100, PCWSTR(text("settings").as_ptr()));
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if is_autostart_enabled() {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                101,
                PCWSTR(text("autostart").as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 102, PCWSTR(text("exit").as_ptr()));
            let mut pos = POINT::default();
            let _ = GetCursorPos(&mut pos);
            let _ = SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                None,
                hwnd,
                None,
            )
            .0 as usize;
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            tray_action(command);
        }
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            crate::tray_popup::ACTION_MESSAGE => {
                tray_action(wp.0);
                return LRESULT(0);
            }
            OPEN_MESSAGE => {
                request_open();
                return LRESULT(0);
            }
            TRAY_MESSAGE => {
                match lp.0 as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => request_open(),
                    WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(hwnd),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                let quit = TRAY_STATE.with(|s| {
                    s.borrow()
                        .as_ref()
                        .is_none_or(|s| s.lock().unwrap_or_else(|e| e.into_inner()).quit)
                });
                if quit {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                crate::tray_popup::dismiss();
                notification(hwnd, NIM_DELETE);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        if message == RegisterWindowMessageW(w!("TaskbarCreated")) {
            notification(hwnd, NIM_ADD);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, message, wp, lp)
    }
}

pub fn run_tray(shared: Arc<Mutex<Shared>>) -> Result<()> {
    TRAY_STATE.with(|s| *s.borrow_mut() = Some(shared));
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            lpszClassName: w!("CursorTrail.Tray.Native"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            bail!("Registering tray window failed: {}", GetLastError().0);
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("CursorTrail.Tray.Native"),
            w!("Cursor Trail tray"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        if !notification(hwnd, NIM_ADD) {
            let _ = DestroyWindow(hwnd);
            bail!("Windows could not add the system tray icon");
        }
        SetTimer(Some(hwnd), 1, 200, None);
        let mut message = MSG::default();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0).0;
            if result == 0 {
                break;
            }
            if result == -1 {
                bail!("Tray message loop failed");
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    TRAY_STATE.with(|s| *s.borrow_mut() = None);
    Ok(())
}
