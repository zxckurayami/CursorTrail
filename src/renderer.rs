//! Direct2D → flip-model DXGI → DirectComposition. Pixels stay on the GPU.
use crate::{
    Shared,
    engine::{Color, DrawCommand, Engine, Point},
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    mem::size_of,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        System::{Com::*, LibraryLoader::*, Threading::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{BOOL, Interface, PCWSTR, w},
};
use windows_numerics::{Matrix3x2, Vector2};

static DISPLAY_DIRTY: AtomicBool = AtomicBool::new(false);
const CLASS: PCWSTR = w!("CursorTrail.NativeGpuOverlay");
const CLEAR: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

struct ComGuard(bool);
impl ComGuard {
    fn new() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() {
            hr.ok()?;
        }
        Ok(Self(true))
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
struct Timer(HANDLE);
impl Timer {
    fn new() -> Result<Self> {
        Ok(Self(unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0))?
        }))
    }
    fn wait(&self, duration: Duration) -> Result<()> {
        if duration.is_zero() {
            return Ok(());
        }
        let due = -((duration.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
        unsafe {
            SetWaitableTimer(self.0, &due, 0, None, None, false)?;
            if WaitForSingleObject(self.0, INFINITE) == WAIT_FAILED {
                return Err(windows::core::Error::from_win32().into());
            }
        }
        Ok(())
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug)]
struct Monitor {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    hz: u32,
}
unsafe extern "system" fn enum_monitor(m: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        if rect.is_null() {
            return BOOL(1);
        }
        let output = &mut *(data.0 as *mut Vec<Monitor>);
        let rect = *rect;
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut hz = 60;
        if GetMonitorInfoW(m, (&mut info as *mut MONITORINFOEXW).cast()).as_bool() {
            let mut mode = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
                && mode.dmDisplayFrequency > 1
            {
                hz = mode.dmDisplayFrequency;
            }
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width > 0 && height > 0 {
            output.push(Monitor {
                left: rect.left,
                top: rect.top,
                width: width as u32,
                height: height as u32,
                hz,
            });
        }
        BOOL(1)
    }
}
fn monitors() -> Result<Vec<Monitor>> {
    let mut output = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor),
            LPARAM((&mut output as *mut Vec<Monitor>) as isize),
        )
        .ok()?;
    }
    if output.is_empty() {
        bail!("Windows reported no active display")
    };
    Ok(output)
}
unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND | WM_CLOSE => LRESULT(1),
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_POWERBROADCAST => {
            DISPLAY_DIRTY.store(true, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    }
}
fn register_class() -> Result<()> {
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: HINSTANCE(GetModuleHandleW(None)?.0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_win32().into());
        }
    }
    Ok(())
}
fn create_device(driver: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.context("D3D11 returned no device")
}
struct Gpu {
    d3d: ID3D11Device,
    factory: IDXGIFactory2,
    d2d_factory: ID2D1Factory1,
    d2d: ID2D1Device,
    composition: IDCompositionDevice,
    mode: &'static str,
}
impl Gpu {
    fn new() -> Result<Self> {
        let (d3d, mode) = match create_device(D3D_DRIVER_TYPE_HARDWARE) {
            Ok(d) => (d, "GPU"),
            Err(hw) => (
                create_device(D3D_DRIVER_TYPE_WARP)
                    .with_context(|| format!("Hardware: {hw}; WARP fallback"))?,
                "WARP",
            ),
        };
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            if let Ok(latency) = dxgi.cast::<IDXGIDevice1>() {
                let _ = latency.SetMaximumFrameLatency(1);
            }
            let factory = dxgi.GetAdapter()?.GetParent()?;
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = d2d_factory.CreateDevice(&dxgi)?;
            let composition = DCompositionCreateDevice(&dxgi)?;
            Ok(Self {
                d3d,
                factory,
                d2d_factory,
                d2d,
                composition,
                mode,
            })
        }
    }
}
struct Surface {
    hwnd: HWND,
    monitor: Monitor,
    context: ID2D1DeviceContext,
    _bitmap: ID2D1Bitmap1,
    swapchain: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    brush: ID2D1SolidColorBrush,
    flower_bitmap: ID2D1Bitmap1,
    stroke: ID2D1StrokeStyle,
    has_content: bool,
}
impl Surface {
    fn exclude_settings(&self, bounds: Option<RECT>) -> Result<()> {
        unsafe {
            let Some(bounds) = bounds else {
                if SetWindowRgn(self.hwnd, None, false) == 0 {
                    bail!("Clear overlay exclusion region");
                }
                return Ok(());
            };
            let region = CreateRectRgn(0, 0, self.monitor.width as i32, self.monitor.height as i32);
            let hole = CreateRectRgn(
                bounds.left - self.monitor.left,
                bounds.top - self.monitor.top,
                bounds.right - self.monitor.left,
                bounds.bottom - self.monitor.top,
            );
            CombineRgn(Some(region), Some(region), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
            if SetWindowRgn(self.hwnd, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                bail!("Exclude settings from desktop overlay");
            }
        }
        Ok(())
    }
    fn new(gpu: &Gpu, monitor: Monitor) -> Result<Self> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("Cursor Trail overlay"),
                WS_POPUP,
                monitor.left,
                monitor.top,
                monitor.width as i32,
                monitor.height as i32,
                None,
                None,
                Some(HINSTANCE(GetModuleHandleW(None)?.0)),
                None,
            )?
        };
        // Layered + transparent is required for mouse forwarding across processes.
        // Constant window alpha does not read back the DirectComposition surface.
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        }
        let result = (|| -> Result<Self> {
            unsafe {
                let context = gpu
                    .d2d
                    .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: monitor.width,
                    Height: monitor.height,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                };
                let swapchain = gpu
                    .factory
                    .CreateSwapChainForComposition(&gpu.d3d, &desc, None)?;
                let surface: IDXGISurface = swapchain.GetBuffer(0)?;
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                let bitmap = context.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
                context.SetTarget(&bitmap);
                context.SetDpi(96.0, 96.0);
                let brush = context.CreateSolidColorBrush(&CLEAR, None)?;
                // Exported from the original Qt renderer. Decode and upload only at device creation.
                let sprite =
                    image::load_from_memory(include_bytes!("../assets/sakura.png"))?.into_rgba8();
                let (sprite_width, sprite_height) = sprite.dimensions();
                let mut pixels = sprite.into_raw();
                for p in pixels.chunks_exact_mut(4) {
                    let a = p[3] as u16;
                    let r = (p[0] as u16 * a / 255) as u8;
                    p[0] = (p[2] as u16 * a / 255) as u8;
                    p[1] = (p[1] as u16 * a / 255) as u8;
                    p[2] = r;
                }
                let flower_bitmap = context.CreateBitmap(
                    D2D_SIZE_U {
                        width: sprite_width,
                        height: sprite_height,
                    },
                    Some(pixels.as_ptr().cast()),
                    sprite_width * 4,
                    &D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    },
                )?;
                let stroke = gpu.d2d_factory.cast::<ID2D1Factory>()?.CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                    },
                    None,
                )?;
                let target = gpu.composition.CreateTargetForHwnd(hwnd, true)?;
                let visual = gpu.composition.CreateVisual()?;
                visual.SetContent(&swapchain)?;
                target.SetRoot(&visual)?;
                gpu.composition.Commit()?;
                Ok(Self {
                    hwnd,
                    monitor,
                    context,
                    _bitmap: bitmap,
                    swapchain,
                    _target: target,
                    _visual: visual,
                    brush,
                    flower_bitmap,
                    stroke,
                    has_content: false,
                })
            }
        })();
        if result.is_err() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        result
    }
    fn intersects(&self, c: &DrawCommand) -> bool {
        let (l, t, r, b) = bounds(c);
        let m = &self.monitor;
        r >= m.left as f32
            && b >= m.top as f32
            && l <= (m.left as f32 + m.width as f32)
            && t <= (m.top as f32 + m.height as f32)
    }
    fn point(&self, p: &Point) -> Vector2 {
        Vector2 {
            X: p.x - self.monitor.left as f32,
            Y: p.y - self.monitor.top as f32,
        }
    }
    fn render(&mut self, commands: &[DrawCommand], visible: bool) -> Result<()> {
        let content = commands.iter().any(|c| self.intersects(c));
        if !content && !self.has_content {
            return Ok(());
        }
        unsafe {
            self.context.BeginDraw();
            self.context.Clear(Some(&CLEAR));
            self.context
                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let mut aliased = false;
            for command in commands {
                if !self.intersects(command) {
                    continue;
                }
                match command {
                    DrawCommand::Line {
                        from,
                        to,
                        width,
                        color,
                    } => {
                        if aliased {
                            self.context
                                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            aliased = false;
                        }
                        self.brush.SetColor(&d2d_color(color));
                        self.context.DrawLine(
                            self.point(from),
                            self.point(to),
                            &self.brush,
                            *width,
                            &self.stroke,
                        );
                    }
                    DrawCommand::Rect {
                        center,
                        size,
                        color,
                    } => {
                        if !aliased {
                            self.context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                            aliased = true;
                        }
                        let p = self.point(center);
                        let h = size * 0.5;
                        self.brush.SetColor(&d2d_color(color));
                        self.context.FillRectangle(
                            &D2D_RECT_F {
                                left: (p.X - h).round(),
                                top: (p.Y - h).round(),
                                right: (p.X + h).round(),
                                bottom: (p.Y + h).round(),
                            },
                            &self.brush,
                        );
                    }
                    DrawCommand::Flower {
                        center,
                        size,
                        rotation,
                        color,
                    } => {
                        if aliased {
                            self.context
                                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            aliased = false;
                        }
                        self.flower(self.point(center), *size, *rotation, color);
                    }
                }
            }
            self.context.EndDraw(None, None)?;
            self.swapchain.Present(0, DXGI_PRESENT(0)).ok()?;
            if visible && content != self.has_content {
                if content {
                    SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    )?;
                } else {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
        }
        self.has_content = content;
        Ok(())
    }
    unsafe fn flower(&self, p: Vector2, size: f32, rotation: f32, color: &Color) {
        unsafe {
            let r = size * 0.5;
            let (sin, cos) = rotation.sin_cos();
            self.context.SetTransform(&Matrix3x2 {
                M11: cos,
                M12: sin,
                M21: -sin,
                M22: cos,
                M31: p.X,
                M32: p.Y,
            });
            self.context.DrawBitmap(
                &self.flower_bitmap,
                Some(&D2D_RECT_F {
                    left: -r,
                    top: -r,
                    right: r,
                    bottom: r,
                }),
                color.a,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            self.context.SetTransform(&Matrix3x2 {
                M11: 1.0,
                M22: 1.0,
                ..Default::default()
            });
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
fn d2d_color(c: &Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}
fn bounds(c: &DrawCommand) -> (f32, f32, f32, f32) {
    match c {
        DrawCommand::Line {
            from, to, width, ..
        } => {
            let p = width * 0.5 + 2.0;
            (
                from.x.min(to.x) - p,
                from.y.min(to.y) - p,
                from.x.max(to.x) + p,
                from.y.max(to.y) + p,
            )
        }
        DrawCommand::Rect { center, size, .. } | DrawCommand::Flower { center, size, .. } => {
            let p = size * 0.6 + 2.0;
            (center.x - p, center.y - p, center.x + p, center.y + p)
        }
    }
}
fn pump() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}
fn surfaces(gpu: &Gpu) -> Result<(Vec<Surface>, u32)> {
    let monitors = monitors()?;
    let hz = monitors
        .iter()
        .map(|m| m.hz)
        .max()
        .unwrap_or(60)
        .clamp(60, 240);
    Ok((
        monitors
            .into_iter()
            .map(|m| Surface::new(gpu, m))
            .collect::<Result<_>>()?,
        hz,
    ))
}

fn run_device(shared: &Arc<Mutex<Shared>>) -> Result<()> {
    let gpu = Gpu::new().context("Initialize GPU composition")?;
    let timer = Timer::new()?;
    let (mut surfaces, mut hz) = surfaces(&gpu)?;
    let mut engine = Engine::new();
    let mut commands = Vec::with_capacity(8192);
    let mut settings;
    let mut revision;
    {
        let mut s = shared
            .lock()
            .map_err(|_| anyhow!("Shared state poisoned"))?;
        settings = s.settings.clone();
        revision = s.revision;
        s.renderer_status = format!("Direct2D / DirectComposition · {} · {} Hz", gpu.mode, hz);
    }
    DISPLAY_DIRTY.store(false, Ordering::Release);
    let mut previous = Instant::now();
    let mut last_render = previous - Duration::from_secs(1);
    let mut dirty = true;
    let mut previous_exclusion = None;
    let mut pointer_in_settings = false;
    loop {
        let start = Instant::now();
        if !pump() {
            return Ok(());
        }
        let ui_hwnd;
        {
            let state = shared
                .lock()
                .map_err(|_| anyhow!("Shared state poisoned"))?;
            if state.quit {
                return Ok(());
            }
            ui_hwnd = state.ui_hwnd;
            if revision != state.revision {
                settings = state.settings.clone();
                revision = state.revision;
                dirty = true;
            }
        }
        let exclusion = unsafe {
            let hwnd = HWND(ui_hwnd as *mut std::ffi::c_void);
            let mut bounds = RECT::default();
            (ui_hwnd != 0
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetWindowRect(hwnd, &mut bounds).is_ok())
            .then_some(bounds)
        };
        if exclusion != previous_exclusion {
            for surface in &surfaces {
                surface.exclude_settings(exclusion)?;
            }
            previous_exclusion = exclusion;
            dirty = true;
        }
        if DISPLAY_DIRTY.swap(false, Ordering::AcqRel) {
            surfaces.clear();
            let rebuilt = self::surfaces(&gpu)?;
            surfaces = rebuilt.0;
            hz = rebuilt.1;
            engine.reset();
            for surface in &surfaces {
                surface.exclude_settings(exclusion)?;
            }
            dirty = true;
        }
        let mut cursor = POINT::default();
        unsafe {
            GetCursorPos(&mut cursor)?;
        }
        let dt = start.duration_since(previous).as_secs_f32().min(0.1);
        previous = start;
        let inside = exclusion.is_some_and(|r| {
            cursor.x >= r.left && cursor.x < r.right && cursor.y >= r.top && cursor.y < r.bottom
        });
        let changed = if inside {
            if !pointer_in_settings {
                engine.reset();
            }
            !pointer_in_settings
        } else {
            engine.tick(
                Point {
                    x: cursor.x as f32,
                    y: cursor.y as f32,
                },
                dt,
                &settings,
            )
        };
        pointer_in_settings = inside;
        dirty |= changed;
        if dirty && start.duration_since(last_render) >= Duration::from_secs_f64(1.0 / hz as f64) {
            commands.clear();
            engine.draw_commands(&settings, &mut commands);
            for surface in &mut surfaces {
                surface.render(&commands, true)?;
            }
            last_render = start;
            dirty = false;
        }
        // No BeginDraw, Present, allocations or settings clones while idle.
        let interval = if changed || dirty {
            Duration::from_secs_f64(1.0 / hz.max(120) as f64)
        } else {
            Duration::from_millis(8)
        };
        timer.wait(interval.saturating_sub(start.elapsed()))?;
    }
}
pub fn run(shared: Arc<Mutex<Shared>>) -> Result<()> {
    let _com = ComGuard::new()?;
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    register_class()?;
    let mut last = String::new();
    for attempt in 0..4 {
        match run_device(&shared) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = format!("{e:#}");
                let mut state = shared
                    .lock()
                    .map_err(|_| anyhow!("Shared state poisoned"))?;
                if state.quit {
                    return Ok(());
                }
                state.renderer_status = "Recovering graphics…".into();
                drop(state);
                if attempt < 3 {
                    std::thread::sleep(Duration::from_millis(100 * (attempt + 1)));
                }
            }
        }
    }
    bail!("GPU recovery failed: {last}")
}
pub fn smoke_test() -> Result<()> {
    let _com = ComGuard::new()?;
    register_class()?;
    let gpu = Gpu::new()?;
    let mut surface = Surface::new(
        &gpu,
        Monitor {
            left: 0,
            top: 0,
            width: 96,
            height: 96,
            hz: 60,
        },
    )?;
    let color = Color {
        r: 1.0,
        g: 0.5,
        b: 0.75,
        a: 0.8,
    };
    surface.render(
        &[
            DrawCommand::Line {
                from: Point { x: 8.0, y: 12.0 },
                to: Point { x: 85.0, y: 82.0 },
                width: 6.0,
                color,
            },
            DrawCommand::Rect {
                center: Point { x: 30.0, y: 25.0 },
                size: 8.0,
                color,
            },
            DrawCommand::Flower {
                center: Point { x: 48.0, y: 48.0 },
                size: 24.0,
                rotation: 0.3,
                color,
            },
        ],
        true,
    )?;
    unsafe {
        gpu.composition.Commit()?;
        gpu.composition.WaitForCommitCompletion()?;
        let hit = WindowFromPoint(POINT { x: 48, y: 48 });
        if hit == surface.hwnd {
            bail!("Overlay intercepted input; click-through verification failed")
        }
    }
    println!(
        "Direct2D + DirectComposition {}: line/pixel/sakura submission and click-through passed",
        gpu.mode
    );
    Ok(())
}
