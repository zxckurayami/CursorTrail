//! Small native popup with real Acrylic and accessible Windows button controls.
use anyhow::Result;
use std::{cell::Cell, mem::size_of};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

struct Popup {
    owner: HWND,
    foreground: HWND,
    labels: [String; 3],
    checked: bool,
    dark: bool,
    translucent: bool,
    scale: f32,
    selected: i32,
    pressed: i32,
    keyboard_hook: HHOOK,
    mouse_hook: HHOOK,
    held_keys: [bool; 256],
    window_owned: bool,
    closing: bool,
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            if !self.keyboard_hook.0.is_null() {
                let _ = UnhookWindowsHookEx(self.keyboard_hook);
            }
            if !self.mouse_hook.0.is_null() {
                let _ = UnhookWindowsHookEx(self.mouse_hook);
            }
            let _ = BufferedPaintUnInit();
        }
    }
}
pub(crate) const ACTION_MESSAGE: u32 = WM_APP + 12;
const MENU_KEY: u32 = WM_APP + 13;
thread_local! {static POPUP:Cell<isize>=const {Cell::new(0)};}
fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}
fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

fn composite_glyph(background: COLORREF, text: COLORREF, alpha: u8, coverage: u8) -> RGBQUAD {
    let coverage = u32::from(coverage);
    let alpha = u32::from(alpha);
    let blend = |shift: u32| {
        let base = (((background.0 >> shift) & 255) * alpha + 127) / 255;
        ((base * (255 - coverage) + ((text.0 >> shift) & 255) * coverage + 127) / 255) as u8
    };
    RGBQUAD {
        rgbRed: blend(0),
        rgbGreen: blend(8),
        rgbBlue: blend(16),
        rgbReserved: (alpha + ((255 - alpha) * coverage + 127) / 255) as u8,
    }
}

fn blend_pixel(base: RGBQUAD, foreground: RGBQUAD, coverage: u8) -> RGBQUAD {
    let coverage = u32::from(coverage);
    let channel = |base: u8, foreground: u8| {
        ((u32::from(base) * (255 - coverage) + u32::from(foreground) * coverage + 127) / 255) as u8
    };
    RGBQUAD {
        rgbRed: channel(base.rgbRed, foreground.rgbRed),
        rgbGreen: channel(base.rgbGreen, foreground.rgbGreen),
        rgbBlue: channel(base.rgbBlue, foreground.rgbBlue),
        rgbReserved: channel(base.rgbReserved, foreground.rgbReserved),
    }
}

fn rounded_coverage(x: i32, y: i32, width: i32, height: i32, radius: f32) -> u8 {
    if x < 0 || y < 0 || x >= width || y >= height {
        return 0;
    }
    let x = x as f32 + 0.5;
    let y = y as f32 + 0.5;
    let dx = (radius - x).max(x - (width as f32 - radius)).max(0.0);
    let dy = (radius - y).max(y - (height as f32 - radius)).max(0.0);
    ((radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8
}

unsafe fn paint(hwnd: HWND, target: HDC, bounds: RECT, row: Option<usize>, focused: bool) {
    unsafe {
        let data = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup);
        let selected = row.is_some_and(|i| data.selected == i as i32);
        let focused = focused || selected;
        let (base, base_alpha, highlight, text, accent) = if data.dark {
            (
                rgb(25, 26, 30),
                64,
                rgb(46, 72, 84),
                rgb(241, 242, 244),
                rgb(133, 207, 238),
            )
        } else {
            (
                rgb(245, 247, 250),
                58,
                rgb(198, 226, 240),
                rgb(28, 33, 40),
                rgb(20, 105, 151),
            )
        };
        let base_pixel = composite_glyph(
            base,
            text,
            if data.translucent { base_alpha } else { 255 },
            0,
        );
        let highlight_pixel =
            composite_glyph(highlight, text, if data.translucent { 205 } else { 255 }, 0);
        let text_pixel = composite_glyph(text, text, 255, 255);
        let accent_pixel = composite_glyph(accent, accent, 255, 255);
        let mut dc = HDC::default();
        let buffer = BeginBufferedPaint(target, &bounds, BPBF_TOPDOWNDIB, None, &mut dc);
        if buffer == 0 {
            return;
        }
        let brush = CreateSolidBrush(rgb(0, 0, 0));
        FillRect(dc, &bounds, brush);
        let _ = DeleteObject(brush.into());
        if let Some(row) = row {
            // Render a grayscale glyph mask. GDI's alpha bytes are undefined;
            // compose the mask explicitly into our premultiplied glass surface.
            SetTextColor(dc, rgb(255, 255, 255));
            SetBkMode(dc, TRANSPARENT);
            let font = CreateFontW(
                -px(15, data.scale),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI"),
            );
            let previous = SelectObject(dc, font.into());
            let mut label: Vec<u16> = data.labels[row].encode_utf16().collect();
            let mut rect = RECT {
                left: px(42, data.scale),
                top: 0,
                right: bounds.right - px(12, data.scale),
                bottom: bounds.bottom,
            };
            DrawTextW(
                dc,
                &mut label,
                &mut rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, previous);
            let _ = DeleteObject(font.into());
            let icon_font = CreateFontW(
                -px(16, data.scale),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe MDL2 Assets"),
            );
            let previous = SelectObject(dc, icon_font.into());
            let mut icon = [match row {
                0 => 0xe713,
                1 => {
                    if data.checked {
                        0xe73d
                    } else {
                        0xe739
                    }
                }
                _ => 0xe7e8,
            }];
            let mut rect = RECT {
                left: px(12, data.scale),
                top: 0,
                right: px(30, data.scale),
                bottom: bounds.bottom,
            };
            DrawTextW(
                dc,
                &mut icon,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, previous);
            let _ = DeleteObject(icon_font.into());
        }
        let mut bits = std::ptr::null_mut();
        let mut stride = 0;
        if GetBufferedPaintBits(buffer, &mut bits, &mut stride).is_ok() && !bits.is_null() {
            for y in 0..bounds.bottom - bounds.top {
                for x in 0..bounds.right - bounds.left {
                    let pixel = &mut *bits.offset((y * stride + x) as isize);
                    let glyph = pixel.rgbRed.max(pixel.rgbGreen).max(pixel.rgbBlue);
                    // Paint each child's corner with the exact parent material,
                    // then blend a 10-DIP rounded highlight over it. Transparent
                    // holes would otherwise expose a differently tinted backing.
                    let coverage = if selected {
                        rounded_coverage(
                            x,
                            y,
                            bounds.right - bounds.left,
                            bounds.bottom - bounds.top,
                            10.0 * data.scale,
                        )
                    } else {
                        0
                    };
                    let plate = blend_pixel(base_pixel, highlight_pixel, coverage);
                    *pixel = blend_pixel(plate, text_pixel, glyph);
                    if focused {
                        let indicator = rounded_coverage(
                            x - px(3, data.scale),
                            y - px(11, data.scale),
                            px(3, data.scale),
                            px(14, data.scale),
                            1.5 * data.scale,
                        );
                        *pixel = blend_pixel(*pixel, accent_pixel, indicator);
                    }
                }
            }
        }
        let _ = EndBufferedPaint(buffer, true);
    }
}
unsafe fn select_row(hwnd: HWND, row: i32) {
    unsafe {
        let data = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup);
        if data.selected == row {
            return;
        }
        data.selected = row;
        for id in 100..103 {
            if let Ok(child) = GetDlgItem(Some(hwnd), id) {
                let _ = InvalidateRect(Some(child), None, false);
            }
        }
    }
}

unsafe fn menu_key(hwnd: HWND, key: u16, shift: bool) {
    unsafe {
        let data = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup);
        let current = data.selected;
        if key == VK_ESCAPE.0 {
            close(hwnd);
        } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
            let _ = PostMessageW(
                Some(hwnd),
                WM_COMMAND,
                WPARAM((100 + current) as usize),
                LPARAM(0),
            );
        } else if [VK_UP.0, VK_DOWN.0, VK_TAB.0, VK_HOME.0, VK_END.0].contains(&key) {
            let next = if key == VK_HOME.0 {
                0
            } else if key == VK_END.0 {
                2
            } else if key == VK_UP.0 || (key == VK_TAB.0 && shift) {
                (current + 2) % 3
            } else {
                (current + 1) % 3
            };
            select_row(hwnd, next);
        }
    }
}

unsafe fn route_key(hwnd: HWND, key: usize, up: bool, modified: bool, shift: bool) -> bool {
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup;
        if pointer.is_null() || (*pointer).closing || key >= 256 {
            return false;
        }
        let same_foreground = GetForegroundWindow() == (*pointer).foreground;
        let action = [VK_ESCAPE.0, VK_RETURN.0, VK_SPACE.0].contains(&(key as u16));
        if up && (*pointer).held_keys[key] {
            (*pointer).held_keys[key] = false;
            // Activate on release so the Shell receives neither half of the key press.
            if action && same_foreground && !modified {
                let _ = PostMessageW(Some(hwnd), MENU_KEY, WPARAM(key), LPARAM(0));
            } else if !same_foreground || modified {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return true;
        }
        if !same_foreground || modified {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        } else if !up {
            let navigation =
                [VK_UP.0, VK_DOWN.0, VK_TAB.0, VK_HOME.0, VK_END.0].contains(&(key as u16));
            if action || navigation {
                (*pointer).held_keys[key] = true;
                if navigation {
                    let _ = PostMessageW(
                        Some(hwnd),
                        MENU_KEY,
                        WPARAM(key),
                        LPARAM(isize::from(shift)),
                    );
                }
                return true;
            }
            if ![VK_SHIFT.0, VK_LSHIFT.0, VK_RSHIFT.0].contains(&(key as u16)) {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        false
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let hwnd = POPUP.with(|current| HWND(current.get() as *mut _));
            let event = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            let up = wp.0 as u32 == WM_KEYUP || wp.0 as u32 == WM_SYSKEYUP;
            let modified = event.flags.contains(LLKHF_ALTDOWN)
                || GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                || GetAsyncKeyState(VK_LWIN.0 as i32) < 0
                || GetAsyncKeyState(VK_RWIN.0 as i32) < 0;
            if route_key(
                hwnd,
                event.vkCode as usize,
                up,
                modified,
                GetAsyncKeyState(VK_SHIFT.0 as i32) < 0,
            ) {
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // The common high-rate mouse-move path does no window queries or rendering.
        if code == HC_ACTION as i32
            && [
                WM_LBUTTONDOWN,
                WM_RBUTTONDOWN,
                WM_MBUTTONDOWN,
                WM_XBUTTONDOWN,
                WM_MOUSEWHEEL,
                WM_MOUSEHWHEEL,
            ]
            .contains(&(wp.0 as u32))
        {
            let hwnd = POPUP.with(|current| HWND(current.get() as *mut _));
            let event = &*(lp.0 as *const MSLLHOOKSTRUCT);
            dismiss_outside(hwnd, event.pt);
        }
        // An outside click still reaches its original application or notification icon.
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe fn dismiss_outside(hwnd: HWND, point: POINT) {
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_ok()
            && (point.x < rect.left
                || point.x >= rect.right
                || point.y < rect.top
                || point.y >= rect.bottom)
        {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        let parent = GetParent(hwnd).unwrap_or_default();
        if msg == WM_MOUSEMOVE {
            let row = GetDlgCtrlID(hwnd) - 100;
            select_row(parent, row);
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut track);
        }
        if msg == WM_MOUSELEAVE {
            let data = &mut *(GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut Popup);
            data.pressed = -1;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if msg == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK {
            let row = GetDlgCtrlID(hwnd) - 100;
            (*(GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut Popup)).pressed = row;
            select_row(parent, row);
            // DefWindowProc for a native button calls SetFocus on mouse-down.
            return LRESULT(0);
        }
        if msg == WM_LBUTTONUP {
            let data = &mut *(GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut Popup);
            let row = GetDlgCtrlID(hwnd) - 100;
            let activate = data.pressed == row;
            data.pressed = -1;
            if activate {
                let _ = PostMessageW(
                    Some(parent),
                    WM_COMMAND,
                    WPARAM((100 + row) as usize),
                    LPARAM(hwnd.0 as isize),
                );
            }
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN {
            menu_key(parent, wp.0 as u16, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0);
            return LRESULT(0);
        }
        if msg == WM_SETFOCUS || msg == WM_KILLFOCUS {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

unsafe fn close(hwnd: HWND) {
    unsafe {
        let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup;
        if data.is_null() || (*data).closing {
            return;
        }
        (*data).closing = true;
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup;
        if !pointer.is_null() {
            match msg {
                WM_NCCALCSIZE | WM_NCPAINT => return LRESULT(0),
                WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, LPARAM(-1)),
                WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
                WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
                MENU_KEY => {
                    menu_key(hwnd, wp.0 as u16, lp.0 != 0);
                    return LRESULT(0);
                }
                WM_KEYDOWN => {
                    menu_key(hwnd, wp.0 as u16, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0);
                    return LRESULT(0);
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut rect = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rect);
                    paint(hwnd, dc, rect, None, false);
                    let _ = EndPaint(hwnd, &ps);
                    return LRESULT(0);
                }
                WM_DRAWITEM => {
                    let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                    paint(
                        hwnd,
                        item.hDC,
                        item.rcItem,
                        Some((item.CtlID - 100) as usize),
                        item.itemState.0 & ODS_FOCUS.0 != 0,
                    );
                    return LRESULT(1);
                }
                WM_COMMAND => {
                    let action = wp.0 & 0xffff;
                    if (100..103).contains(&action) && wp.0 >> 16 == BN_CLICKED as usize {
                        let owner = (*pointer).owner;
                        close(hwnd);
                        let _ =
                            PostMessageW(Some(owner), ACTION_MESSAGE, WPARAM(action), LPARAM(0));
                    }
                    return LRESULT(0);
                }
                WM_TIMER => {
                    if GetForegroundWindow() != (*pointer).foreground
                        || !IsWindow(Some((*pointer).owner)).as_bool()
                    {
                        close(hwnd);
                    }
                    return LRESULT(0);
                }
                WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => {
                    close(hwnd);
                    return LRESULT(0);
                }
                WM_CLOSE => {
                    close(hwnd);
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    POPUP.with(|current| {
                        if current.get() == hwnd.0 as isize {
                            current.set(0);
                        }
                    });
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if (*pointer).window_owned {
                        drop(Box::from_raw(pointer));
                    }
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub(crate) fn dismiss() {
    POPUP.with(|current| unsafe { close(HWND(current.get() as *mut _)) });
}

pub fn show(owner: HWND, labels: [String; 3], checked: bool, dark: bool) -> Result<()> {
    let mut pos = POINT::default();
    unsafe { GetCursorPos(&mut pos)? };
    show_at(owner, labels, checked, dark, pos)
}

fn show_at(owner: HWND, labels: [String; 3], checked: bool, dark: bool, pos: POINT) -> Result<()> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("CursorTrail.Tray.Popup");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(popup_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        });
        dismiss();
        BufferedPaintInit()?;
        let mut data = Box::new(Popup {
            owner,
            foreground: GetForegroundWindow(),
            labels,
            checked,
            dark,
            translucent: false,
            scale: 1.0,
            selected: 0,
            pressed: -1,
            keyboard_hook: HHOOK::default(),
            mouse_hook: HHOOK::default(),
            held_keys: [false; 256],
            window_owned: false,
            closing: false,
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Cursor Trail menu"),
            WS_POPUP | WS_CLIPCHILDREN,
            pos.x,
            pos.y,
            1,
            1,
            None,
            None,
            Some(instance),
            Some((&mut *data as *mut Popup).cast()),
        )?;
        data.window_owned = true;
        let data = Box::into_raw(data);
        POPUP.with(|current| current.set(hwnd.0 as isize));
        let configure = (|| -> Result<()> {
            (*data).scale = GetDpiForWindow(hwnd) as f32 / 96.0;
            let scale = (*data).scale;
            let width = px(256, scale);
            let height = px(136, scale);
            let monitor = MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let x = (pos.x - width).clamp(info.rcWork.left, info.rcWork.right - width);
            let y = (pos.y - height).clamp(info.rcWork.top, info.rcWork.bottom - height);
            (*data).translucent =
                crate::platform::apply_popup_backdrop(hwnd.0 as isize, dark).unwrap_or(false);
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            )?;
            for (row, y) in [8, 44, 92].into_iter().enumerate() {
                let label: Vec<u16> = (*data).labels[row].encode_utf16().chain(Some(0)).collect();
                let child = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("BUTTON"),
                    PCWSTR(label.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    px(8, scale),
                    px(y, scale),
                    width - px(16, scale),
                    px(36, scale),
                    Some(hwnd),
                    Some(HMENU((100 + row) as *mut _)),
                    Some(instance),
                    None,
                )?;
                let _ = SetWindowSubclass(child, Some(button_proc), 1, 0);
            }
            // The Shell overflow must keep foreground focus. Hooks exist only while this
            // nonactivating menu is open; callbacks just forward menu keys or dismiss it.
            (*data).keyboard_hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(instance), 0)?;
            (*data).mouse_hook =
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(instance), 0)?;
            if SetTimer(Some(hwnd), 1, 50, None) == 0 {
                return Err(windows::core::Error::from_win32().into());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(())
        })();
        if configure.is_err() {
            close(hwnd);
        }
        configure?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tray_popup_tests.rs"]
mod tests;
