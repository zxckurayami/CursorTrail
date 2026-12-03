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
    labels: [String; 3],
    checked: bool,
    dark: bool,
    scale: f32,
    hover: i32,
    closing: bool,
}
thread_local! {static POPUP:Cell<isize>=const {Cell::new(0)};}
fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}
fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

unsafe fn paint(hwnd: HWND, target: HDC, bounds: RECT, row: Option<usize>, focused: bool) {
    unsafe {
        let data = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Popup);
        let selected = row.is_some_and(|i| data.hover == i as i32 || focused);
        let (background, alpha, text) = if data.dark {
            (
                if selected {
                    rgb(39, 61, 71)
                } else {
                    rgb(15, 16, 18)
                },
                if selected { 215u8 } else { 155 },
                rgb(241, 242, 244),
            )
        } else {
            (
                if selected {
                    rgb(175, 199, 212)
                } else {
                    rgb(154, 155, 157)
                },
                if selected { 225u8 } else { 160 },
                rgb(28, 33, 40),
            )
        };
        let mut dc = HDC::default();
        let buffer = BeginBufferedPaint(target, &bounds, BPBF_TOPDOWNDIB, None, &mut dc);
        if buffer == 0 {
            return;
        }
        let brush = CreateSolidBrush(if row.is_some() {
            rgb(0, 0, 0)
        } else {
            background
        });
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
            let mut bits = std::ptr::null_mut();
            let mut stride = 0;
            if GetBufferedPaintBits(buffer, &mut bits, &mut stride).is_ok() && !bits.is_null() {
                for y in 0..bounds.bottom - bounds.top {
                    for x in 0..bounds.right - bounds.left {
                        let pixel = &mut *bits.offset((y * stride + x) as isize);
                        let coverage = pixel.rgbRed.max(pixel.rgbGreen).max(pixel.rgbBlue) as u32;
                        let blend = |shift: u32| {
                            ((((background.0 >> shift) & 255) * (255 - coverage)
                                + ((text.0 >> shift) & 255) * coverage
                                + 127)
                                / 255) as u8
                        };
                        pixel.rgbRed = blend(0);
                        pixel.rgbGreen = blend(8);
                        pixel.rgbBlue = blend(16);
                        pixel.rgbReserved =
                            (alpha as u32 + ((255 - alpha as u32) * coverage + 127) / 255) as u8;
                    }
                }
            }
        } else {
            let _ = BufferedPaintSetAlpha(buffer, Some(&bounds), alpha);
        }
        if focused {
            let rect = RECT {
                left: 0,
                top: px(10, data.scale),
                right: px(2, data.scale),
                bottom: bounds.bottom - px(10, data.scale),
            };
            let accent = CreateSolidBrush(if data.dark {
                rgb(133, 207, 238)
            } else {
                rgb(20, 105, 151)
            });
            FillRect(dc, &rect, accent);
            let _ = DeleteObject(accent.into());
            let _ = BufferedPaintSetAlpha(buffer, Some(&rect), 255);
        }
        let _ = EndBufferedPaint(buffer, true);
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
            let data = &mut *(GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut Popup);
            let row = GetDlgCtrlID(hwnd) - 100;
            if data.hover != row {
                data.hover = row;
                let _ = InvalidateRect(Some(parent), None, false);
                for id in 100..103 {
                    if let Ok(child) = GetDlgItem(Some(parent), id) {
                        let _ = InvalidateRect(Some(child), None, false);
                    }
                }
                let _ = SetFocus(Some(hwnd));
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut track);
        }
        if msg == WM_MOUSELEAVE {
            (*(GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut Popup)).hover = -1;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if msg == WM_KEYDOWN {
            let key = wp.0 as u16;
            if key == VK_ESCAPE.0 {
                close(parent);
                return LRESULT(0);
            }
            if key == VK_RETURN.0 {
                let _ = PostMessageW(
                    Some(parent),
                    WM_COMMAND,
                    WPARAM(GetDlgCtrlID(hwnd) as usize),
                    LPARAM(hwnd.0 as isize),
                );
                return LRESULT(0);
            }
            if [VK_UP.0, VK_DOWN.0, VK_TAB.0, VK_HOME.0, VK_END.0].contains(&key) {
                let current = GetDlgCtrlID(hwnd) - 100;
                let next = if key == VK_HOME.0 {
                    0
                } else if key == VK_END.0 {
                    2
                } else if key == VK_UP.0 || (key == VK_TAB.0 && GetKeyState(VK_SHIFT.0 as i32) < 0)
                {
                    (current + 2) % 3
                } else {
                    (current + 1) % 3
                };
                if let Ok(child) = GetDlgItem(Some(parent), 100 + next) {
                    let _ = SetFocus(Some(child));
                }
                return LRESULT(0);
            }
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
                WM_NCHITTEST => {
                    let result = DefWindowProcW(hwnd, msg, wp, lp);
                    return if (10..=17).contains(&result.0) {
                        LRESULT(HTCLIENT as isize)
                    } else {
                        result
                    };
                }
                WM_SETFOCUS => {
                    if let Ok(child) = GetDlgItem(Some(hwnd), 100) {
                        let _ = SetFocus(Some(child));
                    }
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
                        close(hwnd);
                        crate::platform::tray_action(action);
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
                    drop(Box::from_raw(pointer));
                    let _ = BufferedPaintUnInit();
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub fn show(_owner: HWND, labels: [String; 3], checked: bool, dark: bool) -> Result<()> {
    unsafe {
        let _ = BufferedPaintInit();
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("CursorTrail.Tray.Popup");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(popup_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        });
        POPUP.with(|current| {
            let existing = HWND(current.get() as *mut _);
            if IsWindow(Some(existing)).as_bool() {
                close(existing);
            }
        });
        let mut pos = POINT::default();
        GetCursorPos(&mut pos)?;
        let data = Box::into_raw(Box::new(Popup {
            labels,
            checked,
            dark,
            scale: 1.0,
            hover: -1,
            closing: false,
        }));
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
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
            Some(data.cast()),
        )?;
        POPUP.with(|current| current.set(hwnd.0 as isize));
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
        let _ = crate::platform::apply_backdrop(hwnd.0 as isize, dark);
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
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if let Ok(child) = GetDlgItem(Some(hwnd), 100) {
            let _ = SetFocus(Some(child));
        }
    }
    Ok(())
}
