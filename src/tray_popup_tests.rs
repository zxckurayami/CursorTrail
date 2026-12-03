use super::*;
use std::{thread, time::Duration};

#[test]
fn glass_and_opaque_glyph_use_premultiplied_channels() {
    let background = rgb(154, 155, 157);
    let text = rgb(28, 33, 40);
    let glass = composite_glyph(background, text, 160, 0);
    assert_eq!(
        (
            glass.rgbRed,
            glass.rgbGreen,
            glass.rgbBlue,
            glass.rgbReserved
        ),
        (97, 97, 99, 160)
    );
    let glyph = composite_glyph(background, text, 160, 255);
    assert_eq!(
        (
            glyph.rgbRed,
            glyph.rgbGreen,
            glyph.rgbBlue,
            glyph.rgbReserved
        ),
        (28, 33, 40, 255)
    );
}

#[test]
fn every_palette_and_glyph_coverage_stays_premultiplied() {
    for (background, text, alpha) in [
        (rgb(25, 26, 30), rgb(241, 242, 244), 155),
        (rgb(46, 72, 84), rgb(241, 242, 244), 215),
        (rgb(245, 247, 250), rgb(28, 33, 40), 160),
        (rgb(198, 226, 240), rgb(28, 33, 40), 225),
    ] {
        let mut previous_alpha = alpha;
        for coverage in 0..=255 {
            let pixel = composite_glyph(background, text, alpha, coverage);
            assert!(pixel.rgbRed <= pixel.rgbReserved);
            assert!(pixel.rgbGreen <= pixel.rgbReserved);
            assert!(pixel.rgbBlue <= pixel.rgbReserved);
            assert!(pixel.rgbReserved >= previous_alpha);
            previous_alpha = pixel.rgbReserved;
        }
    }
}

thread_local! { static LAST_ACTION: Cell<usize> = const { Cell::new(0) }; }

unsafe extern "system" fn fixture_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == ACTION_MESSAGE {
        LAST_ACTION.with(|action| action.set(wp.0));
        return LRESULT(0);
    }
    // Model the Shell flyout: losing activation hides the containing panel.
    if msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

struct Fixtures(Vec<HWND>);
impl Drop for Fixtures {
    fn drop(&mut self) {
        dismiss();
        for hwnd in self.0.drain(..) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe fn pump() {
    let mut message = MSG::default();
    for _ in 0..1000 {
        if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe fn press(hwnd: HWND, key: VIRTUAL_KEY, shift: bool) {
    unsafe {
        assert!(route_key(hwnd, key.0 as usize, false, false, shift));
        pump();
        assert!(route_key(hwnd, key.0 as usize, true, false, shift));
        pump();
    }
}

unsafe fn selected(hwnd: HWND) -> i32 {
    unsafe { (*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup)).selected }
}

unsafe fn assert_closed(hwnd: HWND, keyboard: HHOOK, mouse: HHOOK) {
    unsafe {
        pump();
        assert!(!IsWindow(Some(hwnd)).as_bool());
        assert_eq!(POPUP.with(Cell::get), 0);
        assert!(
            UnhookWindowsHookEx(keyboard).is_err(),
            "keyboard hook leaked"
        );
        assert!(UnhookWindowsHookEx(mouse).is_err(), "mouse hook leaked");
    }
}

unsafe fn snapshot(hwnd: HWND, dark: bool) {
    unsafe {
        for _ in 0..10 {
            pump();
            thread::sleep(Duration::from_millis(16));
        }
        windows::Win32::Graphics::Dwm::DwmFlush().unwrap();
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).unwrap();
        let (width, height) = (
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        );
        let dc = GetDC(None);
        assert!(!dc.0.is_null());
        // Copy the composed popup once; GetPixel on a screen DC would trigger a
        // separate GPU readback for every pixel and stall the menu's message loop.
        let memory = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, width as i32, height as i32);
        let previous = SelectObject(memory, bitmap.into());
        BitBlt(
            memory,
            0,
            0,
            width as i32,
            height as i32,
            Some(dc),
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        )
        .unwrap();
        SelectObject(memory, previous);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let copied = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, dc);
        assert_eq!(copied, height as i32);
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let image = image::RgbaImage::from_raw(width, height, pixels).unwrap();
        std::fs::create_dir_all("build/qa").unwrap();
        image
            .save(format!(
                "build/qa/tray-{}.png",
                if dark { "dark" } else { "light" }
            ))
            .unwrap();
        let top = image.get_pixel(width - 5, 12);
        let middle = image.get_pixel(width - 5, 70);
        for channel in 0..3 {
            assert!(
                top[channel].abs_diff(middle[channel]) <= 8,
                "caption band remains: top={top:?}, middle={middle:?}"
            );
        }
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn native_popup_keeps_foreground_routes_commands_and_releases_hooks() {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let class = w!("CursorTrail.Tests.TrayFixture");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(fixture_proc),
            hInstance: instance,
            lpszClassName: class,
            hbrBackground: HBRUSH(GetStockObject(GRAY_BRUSH).0),
            ..Default::default()
        });
        let mut fixtures = Fixtures(Vec::new());
        for x in [80, 700] {
            fixtures.0.push(
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    class,
                    w!("Cursor Trail test fixture"),
                    WS_OVERLAPPEDWINDOW,
                    x,
                    80,
                    600,
                    420,
                    None,
                    None,
                    Some(instance),
                    None,
                )
                .unwrap(),
            );
        }
        let owner = fixtures.0[0];
        let _ = ShowWindow(owner, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(owner);
        pump();
        assert_eq!(
            GetForegroundWindow(),
            owner,
            "interactive desktop foreground permission required"
        );
        let mut anchor = POINT { x: 500, y: 320 };
        assert!(ClientToScreen(owner, &mut anchor).as_bool());
        let labels = ["Settings", "Autostart: off", "Exit"].map(str::to_owned);
        for dark in [false, true] {
            for iteration in 0..8 {
                LAST_ACTION.with(|action| action.set(0));
                show_at(owner, labels.clone(), false, dark, anchor).unwrap();
                pump();
                let hwnd = POPUP.with(|popup| HWND(popup.get() as *mut _));
                assert!(IsWindow(Some(hwnd)).as_bool());
                assert_ne!(
                    GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize,
                    0
                );
                assert_eq!(GetForegroundWindow(), owner);
                assert!(
                    IsWindowVisible(owner).as_bool(),
                    "flyout fixture lost activation"
                );
                let mut backdrop = 0u32;
                if windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                    hwnd,
                    windows::Win32::Graphics::Dwm::DWMWA_SYSTEMBACKDROP_TYPE,
                    (&mut backdrop as *mut u32).cast(),
                    4,
                )
                .is_ok()
                {
                    assert_eq!(backdrop, 3, "Desktop Acrylic was disabled");
                }
                let mut client = RECT::default();
                let mut window = RECT::default();
                GetClientRect(hwnd, &mut client).unwrap();
                GetWindowRect(hwnd, &mut window).unwrap();
                assert_eq!(
                    (client.right, client.bottom),
                    (window.right - window.left, window.bottom - window.top)
                );
                assert_eq!(
                    SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None).0,
                    MA_NOACTIVATE as isize
                );
                let data = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup);
                let (keyboard, mouse) = (data.keyboard_hook, data.mouse_hook);
                assert!(!keyboard.0.is_null() && !mouse.0.is_null());
                if iteration == 0 {
                    snapshot(hwnd, dark);
                }
                for (row, label) in labels.iter().enumerate() {
                    let child = GetDlgItem(Some(hwnd), 100 + row as i32).unwrap();
                    let mut text = [0u16; 64];
                    let length = GetWindowTextW(child, &mut text) as usize;
                    assert_eq!(String::from_utf16_lossy(&text[..length]), *label);
                    SendMessageW(child, WM_MOUSEMOVE, None, Some(LPARAM(0x000c000c)));
                    assert_eq!(GetForegroundWindow(), owner);
                    assert!(IsWindowVisible(owner).as_bool());
                }
                press(hwnd, VK_HOME, false);
                for (key, shift, expected) in [
                    (VK_DOWN, false, 1),
                    (VK_UP, false, 0),
                    (VK_TAB, false, 1),
                    (VK_TAB, true, 0),
                    (VK_END, false, 2),
                    (VK_HOME, false, 0),
                ] {
                    press(hwnd, key, shift);
                    assert_eq!(selected(hwnd), expected);
                }
                match iteration {
                    0 => {
                        press(hwnd, VK_RETURN, false);
                        assert_eq!(LAST_ACTION.with(Cell::get), 100);
                    }
                    1 => {
                        press(hwnd, VK_DOWN, false);
                        press(hwnd, VK_SPACE, false);
                        assert_eq!(LAST_ACTION.with(Cell::get), 101);
                    }
                    2 => {
                        press(hwnd, VK_END, false);
                        press(hwnd, VK_RETURN, false);
                        assert_eq!(LAST_ACTION.with(Cell::get), 102);
                    }
                    3 => {
                        press(hwnd, VK_ESCAPE, false);
                        assert_eq!(LAST_ACTION.with(Cell::get), 0);
                    }
                    4 => {
                        assert!(!route_key(hwnd, VK_DOWN.0 as usize, false, true, false));
                        pump();
                        assert_eq!(LAST_ACTION.with(Cell::get), 0);
                    }
                    5 => {
                        let child = GetDlgItem(Some(hwnd), 100).unwrap();
                        SendMessageW(
                            child,
                            WM_LBUTTONDOWN,
                            Some(WPARAM(1)),
                            Some(LPARAM(0x000c000c)),
                        );
                        assert_eq!(GetForegroundWindow(), owner);
                        SendMessageW(child, WM_LBUTTONUP, None, Some(LPARAM(0x000c000c)));
                        pump();
                        assert_eq!(LAST_ACTION.with(Cell::get), 100);
                    }
                    6 => {
                        dismiss_outside(
                            hwnd,
                            POINT {
                                x: window.left + 10,
                                y: window.top + 10,
                            },
                        );
                        pump();
                        assert!(
                            IsWindow(Some(hwnd)).as_bool(),
                            "inside click closed the menu"
                        );
                        dismiss_outside(
                            hwnd,
                            POINT {
                                x: window.right + 1,
                                y: window.bottom + 1,
                            },
                        );
                    }
                    _ => {
                        dismiss();
                    }
                }
                assert_closed(hwnd, keyboard, mouse);
                assert_eq!(GetForegroundWindow(), owner);
            }
        }
        show_at(owner, labels, false, false, anchor).unwrap();
        let hwnd = POPUP.with(|popup| HWND(popup.get() as *mut _));
        let data = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup);
        let (keyboard, mouse) = (data.keyboard_hook, data.mouse_hook);
        let _ = ShowWindow(fixtures.0[1], SW_SHOWNORMAL);
        let _ = SetForegroundWindow(fixtures.0[1]);
        assert_eq!(
            GetForegroundWindow(),
            fixtures.0[1],
            "own fixture activation denied"
        );
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(1)), None);
        assert_closed(hwnd, keyboard, mouse);
    }
}
