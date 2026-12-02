use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, GetStockObject, GetSysColor, GetSysColorBrush, InvalidateRect,
    MonitorFromPoint, Rectangle, ReleaseDC, SelectObject, SetBkMode, SetTextColor, COLOR_3DSHADOW,
    COLOR_BTNFACE, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, DT_CALCRECT, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, FW_BOLD, HDC, HFONT, HGDIOBJ, HOLLOW_BRUSH,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, PS_SOLID,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WindowsProgramming::MulDiv;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IsWindow, KillTimer, RegisterClassW, SendMessageW, SetTimer,
    SetWindowPos, SetWindowTextW, ShowWindow, BN_CLICKED, BS_PUSHBUTTON, CS_DROPSHADOW, HMENU,
    HWND_TOPMOST, MA_NOACTIVATE, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SWP_NOACTIVATE,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_COMMAND, WM_DESTROY, WM_MOUSEACTIVATE, WM_PAINT, WM_SETFONT,
    WM_TIMER, WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_VISIBLE,
};

use super::{ScreenRect, ToastProgress, ToastView};

const ID_ACTION: i32 = 1;
const ID_CLOSE: i32 = 2;
const TIMER_ID: usize = 1;

// Logical (96 DPI) geometry.
const PAD: i32 = 12;
const CLOSE_SIZE: i32 = 24;
const BAR_HEIGHT: i32 = 6;
const BUTTON_WIDTH: i32 = 88;
const BUTTON_HEIGHT: i32 = 26;
const ROW_GAP: i32 = 8;

static REGISTERED: AtomicBool = AtomicBool::new(false);

#[derive(Default, Clone, Copy)]
struct Layout {
    width: i32,
    height: i32,
    title: RECT,
    message: RECT,
    bar: Option<RECT>,
    action: Option<RECT>,
    close: RECT,
}

struct Toast {
    window: HWND,
    action: HWND,
    close: HWND,
    dpi: u32,
    font: HFONT,
    bold: HFONT,
    view: Option<ToastView>,
    layout: Layout,
    pulse: u32,
    visible: bool,
}

thread_local! {
    static TOAST: RefCell<Option<Toast>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn scale(value: i32, dpi: u32) -> i32 {
    // SAFETY: MulDiv is a pure arithmetic function with no pointers.
    unsafe { MulDiv(value, dpi as i32, 96) }
}

fn load_font(dpi: u32, bold: bool) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: metrics is a live NONCLIENTMETRICSW sized by cbSize.
    if let Err(error) = unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut NONCLIENTMETRICSW as *mut core::ffi::c_void),
            0,
            dpi,
        )
    } {
        eprintln!("Writely: could not read the system font for the download notice: {error}");
        return HFONT::default();
    }
    if bold {
        metrics.lfMessageFont.lfWeight = FW_BOLD.0 as i32;
    }
    // SAFETY: lfMessageFont was filled above.
    unsafe { CreateFontIndirectW(&metrics.lfMessageFont) }
}

fn delete_font(font: HFONT) {
    if !font.0.is_null() {
        // SAFETY: the font was created by CreateFontIndirectW and is no longer selected.
        let _ = unsafe { DeleteObject(HGDIOBJ(font.0)) };
    }
}

fn monitor_for(anchor: Option<ScreenRect>) -> windows::Win32::Graphics::Gdi::HMONITOR {
    // SAFETY: plain value arguments.
    unsafe {
        match anchor {
            Some(icon) => MonitorFromPoint(
                POINT {
                    x: (icon.x + icon.width / 2.0) as i32,
                    y: (icon.y + icon.height / 2.0) as i32,
                },
                MONITOR_DEFAULTTONEAREST,
            ),
            None => MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
        }
    }
}

fn monitor_dpi(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> u32 {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: x/y are writable u32s.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.is_ok() && x > 0 {
        x
    } else {
        96
    }
}

fn work_area(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<ScreenRect> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: info is a live MONITORINFO sized by cbSize.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let work = info.rcWork;
    Some(ScreenRect {
        x: work.left as f64,
        y: work.top as f64,
        width: (work.right - work.left) as f64,
        height: (work.bottom - work.top) as f64,
    })
}

fn text_height(dc: HDC, font: HFONT, text: &str, width: i32, flags: u32) -> i32 {
    let mut buffer: Vec<u16> = text.encode_utf16().collect();
    if buffer.is_empty() {
        buffer.push(' ' as u16);
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    // SAFETY: dc is a live DC; the font is selected only for this measurement.
    unsafe {
        let old = SelectObject(dc, HGDIOBJ(font.0));
        DrawTextW(
            dc,
            &mut buffer,
            &mut rect,
            windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(flags | DT_CALCRECT.0 | DT_NOPREFIX.0),
        );
        SelectObject(dc, old);
    }
    rect.bottom - rect.top
}

fn compute_layout(toast: &Toast, view: &ToastView) -> Layout {
    let dpi = toast.dpi;
    let width = scale((super::WIDTH) as i32, dpi);
    let pad = scale(PAD, dpi);
    let close = scale(CLOSE_SIZE, dpi);
    let inner = width - 2 * pad;
    // SAFETY: the window is live; the DC is released below.
    let dc = unsafe { GetDC(Some(toast.window)) };
    let title_h = text_height(dc, toast.bold, &view.title, inner - close, DT_SINGLELINE.0);
    let message_h = text_height(dc, toast.font, &view.message, inner, DT_WORDBREAK.0);
    // SAFETY: dc came from GetDC for this window.
    unsafe {
        ReleaseDC(Some(toast.window), dc);
    }
    let title = RECT {
        left: pad,
        top: pad,
        right: width - pad - close,
        bottom: pad + title_h,
    };
    let mut y = title.bottom + scale(6, dpi);
    let message = RECT {
        left: pad,
        top: y,
        right: width - pad,
        bottom: y + message_h,
    };
    y = message.bottom;
    let bar = if view.progress == ToastProgress::Hidden {
        None
    } else {
        y += scale(ROW_GAP, dpi);
        let rect = RECT {
            left: pad,
            top: y,
            right: width - pad,
            bottom: y + scale(BAR_HEIGHT, dpi),
        };
        y = rect.bottom;
        Some(rect)
    };
    let action = view.action.map(|_| {
        y += scale(ROW_GAP, dpi);
        let rect = RECT {
            left: width - pad - scale(BUTTON_WIDTH, dpi),
            top: y,
            right: width - pad,
            bottom: y + scale(BUTTON_HEIGHT, dpi),
        };
        y = rect.bottom;
        rect
    });
    Layout {
        width,
        height: y + pad,
        title,
        message,
        bar,
        action,
        close: RECT {
            left: width - pad - close + scale(4, dpi),
            top: pad - scale(4, dpi),
            right: width - pad + scale(4, dpi),
            bottom: pad - scale(4, dpi) + close,
        },
    }
}

fn move_child(child: HWND, rect: RECT) {
    // SAFETY: child is a live child window of the notice.
    if let Err(error) = unsafe {
        SetWindowPos(
            child,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE,
        )
    } {
        eprintln!("Writely: could not lay out the download notice: {error}");
    }
}

fn set_font(child: HWND, font: HFONT) {
    // SAFETY: child is live; WM_SETFONT takes the font handle and a redraw flag.
    unsafe {
        SendMessageW(
            child,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

extern "system" fn toast_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            let code = ((wparam.0 >> 16) & 0xffff) as u32;
            if code == BN_CLICKED {
                match id {
                    ID_ACTION => {
                        let action = TOAST.with(|toast| {
                            toast
                                .borrow()
                                .as_ref()
                                .and_then(|t| t.view.as_ref().and_then(|v| v.action))
                        });
                        if let Some(action) = action {
                            super::on_action(action);
                        }
                    }
                    ID_CLOSE => super::on_close(),
                    _ => {}
                }
                return LRESULT(0);
            }
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            match super::current_view() {
                Some(view) => {
                    TOAST.with(|toast| {
                        if let Some(toast) = toast.borrow_mut().as_mut() {
                            toast.pulse = toast.pulse.wrapping_add(1);
                        }
                    });
                    render(&view);
                }
                None => hide(),
            }
            return LRESULT(0);
        }
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_DESTROY => {
            TOAST.with(|toast| {
                if let Some(toast) = toast.borrow_mut().take() {
                    delete_font(toast.font);
                    delete_font(toast.bold);
                }
            });
        }
        _ => {}
    }
    // SAFETY: default handling for every other message.
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

fn paint(window: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: window is the notice; BeginPaint/EndPaint are paired below.
    let dc = unsafe { BeginPaint(window, &mut ps) };
    if dc.is_invalid() {
        return;
    }
    TOAST.with(|toast| {
        let borrowed = toast.borrow();
        let Some(toast) = borrowed.as_ref() else {
            return;
        };
        let Some(view) = toast.view.as_ref() else {
            return;
        };
        let layout = toast.layout;
        // SAFETY: dc is the paint DC; every selected object is restored and
        // every created pen deleted before returning.
        unsafe {
            let client = RECT {
                left: 0,
                top: 0,
                right: layout.width,
                bottom: layout.height,
            };
            FillRect(dc, &client, GetSysColorBrush(COLOR_WINDOW));
            let pen = CreatePen(PS_SOLID, 1, COLORREF(GetSysColor(COLOR_3DSHADOW)));
            let old_pen = SelectObject(dc, HGDIOBJ(pen.0));
            let old_brush = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
            let _ = Rectangle(dc, 0, 0, layout.width, layout.height);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));

            SetBkMode(dc, TRANSPARENT);
            let old_font = SelectObject(dc, HGDIOBJ(toast.bold.0));
            SetTextColor(dc, COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
            let mut title: Vec<u16> = view.title.encode_utf16().collect();
            let mut rect = layout.title;
            DrawTextW(
                dc,
                &mut title,
                &mut rect,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, HGDIOBJ(toast.font.0));
            if view.is_error {
                // Red (#C42B1C), stored as 0x00BBGGRR.
                SetTextColor(dc, COLORREF(0x001C2BC4));
            }
            let mut message: Vec<u16> = view.message.encode_utf16().collect();
            let mut rect = layout.message;
            DrawTextW(
                dc,
                &mut message,
                &mut rect,
                DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
            );
            SelectObject(dc, old_font);

            if let Some(bar) = layout.bar {
                FillRect(dc, &bar, GetSysColorBrush(COLOR_BTNFACE));
                let span = bar.right - bar.left;
                let filled = match view.progress {
                    ToastProgress::Fraction(fraction) => Some(RECT {
                        right: bar.left + (span as f64 * fraction).round() as i32,
                        ..bar
                    }),
                    ToastProgress::Busy => {
                        // A third-width block sliding left to right.
                        let block = span / 3;
                        let steps = 20u32;
                        let offset =
                            ((toast.pulse % steps) as i32 * (span - block)) / (steps as i32 - 1);
                        Some(RECT {
                            left: bar.left + offset,
                            right: bar.left + offset + block,
                            ..bar
                        })
                    }
                    ToastProgress::Hidden => None,
                };
                if let Some(filled) = filled {
                    FillRect(dc, &filled, GetSysColorBrush(COLOR_HIGHLIGHT));
                }
            }
        }
    });
    // SAFETY: paired with BeginPaint above.
    let _ = unsafe { EndPaint(window, &ps) };
}

fn ensure() -> Option<HWND> {
    if let Some(window) = TOAST.with(|toast| toast.borrow().as_ref().map(|t| t.window)) {
        // SAFETY: window came from TOAST.
        if unsafe { IsWindow(Some(window)) }.as_bool() {
            return Some(window);
        }
        TOAST.with(|toast| *toast.borrow_mut() = None);
    }
    // SAFETY: no instance handle is needed to get the current module handle.
    let module = match unsafe { GetModuleHandleW(PCWSTR::null()) } {
        Ok(module) => module,
        Err(error) => {
            eprintln!("Writely: could not create the download notice: {error}");
            return None;
        }
    };
    let instance = HINSTANCE(module.0);
    let class_name = wide("WritelyToast");
    if !REGISTERED.swap(true, Ordering::SeqCst) {
        let class = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(toast_proc),
            hInstance: instance,
            // SAFETY: COLOR_WINDOW is a valid system colour index.
            hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // SAFETY: class points at a live WNDCLASSW with a valid proc.
        if unsafe { RegisterClassW(&class) } == 0 {
            eprintln!("Writely: could not create the download notice: RegisterClassW failed.");
            REGISTERED.store(false, Ordering::SeqCst);
            return None;
        }
    }
    let title = wide("Writely");
    // SAFETY: the class is registered and the strings outlive the call.
    let window = match unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            320,
            120,
            None,
            None,
            Some(instance),
            None,
        )
    } {
        Ok(window) => window,
        Err(error) => {
            eprintln!("Writely: could not create the download notice: {error}");
            return None;
        }
    };
    let preference = DWMWCP_ROUND;
    // SAFETY: preference is a live DWM_WINDOW_CORNER_PREFERENCE for the call.
    if let Err(error) = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const DWM_WINDOW_CORNER_PREFERENCE as *const core::ffi::c_void,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    } {
        // Windows 10 has no rounded corners; the notice stays square.
        eprintln!("Writely: rounded download-notice corners aren't available: {error}");
    }
    let make_button = |text: &str, id: i32| -> Option<HWND> {
        let class = wide("BUTTON");
        let text = wide(text);
        // SAFETY: the strings outlive the call and the parent is live.
        match unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(class.as_ptr()),
                PCWSTR(text.as_ptr()),
                WS_CHILD
                    | WS_VISIBLE
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
                0,
                0,
                10,
                10,
                Some(window),
                Some(HMENU(id as isize as *mut core::ffi::c_void)),
                Some(instance),
                None,
            )
        } {
            Ok(child) => Some(child),
            Err(error) => {
                eprintln!("Writely: could not create the download notice: {error}");
                None
            }
        }
    };
    let action = make_button("Download", ID_ACTION)?;
    let close = make_button("\u{2715}", ID_CLOSE)?;
    TOAST.with(|toast| {
        *toast.borrow_mut() = Some(Toast {
            window,
            action,
            close,
            dpi: 0,
            font: HFONT::default(),
            bold: HFONT::default(),
            view: None,
            layout: Layout::default(),
            pulse: 0,
            visible: false,
        });
    });
    Some(window)
}

/// Updates the content and size; moves the notice only when `place_it`.
fn apply(view: &ToastView, place_it: bool) {
    let Some(window) = TOAST.with(|toast| toast.borrow().as_ref().map(|t| t.window)) else {
        return;
    };
    let anchor = super::tray_rect_physical();
    if anchor.is_none() && place_it {
        super::log_position_fallback(
            "Windows didn't report the tray icon position (it may be in the hidden-icons area)",
        );
    }
    let monitor = monitor_for(anchor);
    let dpi = monitor_dpi(monitor);
    let Some((layout, action, close, old_height)) = TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        let toast = borrowed.as_mut()?;
        if toast.dpi != dpi {
            delete_font(toast.font);
            delete_font(toast.bold);
            toast.font = load_font(dpi, false);
            toast.bold = load_font(dpi, true);
            toast.dpi = dpi;
            set_font(toast.action, toast.font);
            set_font(toast.close, toast.font);
        }
        let old_height = toast.layout.height;
        let layout = compute_layout(toast, view);
        toast.layout = layout;
        toast.view = Some(view.clone());
        Some((layout, toast.action, toast.close, old_height))
    }) else {
        return;
    };
    move_child(close, layout.close);
    let label = wide(view.action.map(|a| a.label()).unwrap_or(""));
    // SAFETY: action is a live child window and the label outlives the call.
    unsafe {
        if let Err(error) = SetWindowTextW(action, PCWSTR(label.as_ptr())) {
            eprintln!("Writely: could not update the download notice button: {error}");
        }
        let _ = ShowWindow(
            action,
            if layout.action.is_some() {
                SW_SHOWNOACTIVATE
            } else {
                SW_HIDE
            },
        );
    }
    if let Some(rect) = layout.action {
        move_child(action, rect);
    }
    if place_it || layout.height != old_height {
        let work = work_area(monitor).unwrap_or(ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 720.0,
        });
        let (x, y) = super::place(
            anchor,
            work,
            layout.width as f64,
            layout.height as f64,
            scale(super::GAP as i32, dpi) as f64,
        );
        // SAFETY: window is the live notice on this thread.
        if let Err(error) = unsafe {
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                x as i32,
                y as i32,
                layout.width,
                layout.height,
                SWP_NOACTIVATE,
            )
        } {
            eprintln!("Writely: could not move the download notice: {error}");
        }
    }
    // SAFETY: window is live; a full repaint draws the new view.
    unsafe {
        let _ = InvalidateRect(Some(window), None, true);
    }
}

pub fn show(view: &ToastView) {
    let Some(window) = ensure() else {
        return;
    };
    apply(view, true);
    let was_visible = TOAST.with(|toast| {
        toast
            .borrow_mut()
            .as_mut()
            .map(|t| std::mem::replace(&mut t.visible, true))
            .unwrap_or(true)
    });
    if !was_visible {
        // SAFETY: window is live; SW_SHOWNOACTIVATE keeps focus where it is.
        let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
    }
    // SAFETY: window is live; re-arming an existing timer id just resets it.
    if unsafe { SetTimer(Some(window), TIMER_ID, super::POLL_MS, None) } == 0 {
        eprintln!(
            "Writely: the download notice won't update by itself: {}",
            windows::core::Error::from_thread()
        );
    }
}

pub fn render(view: &ToastView) {
    if TOAST.with(|toast| toast.borrow().as_ref().map(|t| t.visible)) == Some(true) {
        apply(view, false);
    }
}

pub fn hide() {
    let Some(window) = TOAST.with(|toast| {
        toast.borrow_mut().as_mut().map(|t| {
            t.visible = false;
            t.window
        })
    }) else {
        return;
    };
    // SAFETY: window is the live notice; the timer may already be gone.
    unsafe {
        let _ = KillTimer(Some(window), TIMER_ID);
        let _ = ShowWindow(window, SW_HIDE);
    }
}
