use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, GetSysColor, GetSysColorBrush, COLOR_3DSHADOW, COLOR_BTNFACE, COLOR_GRAYTEXT,
    COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, HBRUSH,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::SetWindowTheme;

const DARK_WINDOW: u32 = 0x0020_2020;
const DARK_CONTROL: u32 = 0x002D_2D2D;
const DARK_BORDER: u32 = 0x0050_5050;
const DARK_TEXT: u32 = 0x00F2_F2F2;
const DARK_MUTED_TEXT: u32 = 0x00B8_B8B8;
const DARK_ERROR: u32 = 0x0045_5BEF;
const DARK_INSERT: u32 = 0x0078_D96A;
const DARK_HIGHLIGHT: u32 = 0x00D4_8C3A;

static DARK: AtomicBool = AtomicBool::new(false);
static BACKGROUND_BRUSH: AtomicIsize = AtomicIsize::new(0);
static CONTROL_BRUSH: AtomicIsize = AtomicIsize::new(0);
static BUTTON_BRUSH: AtomicIsize = AtomicIsize::new(0);
static HIGHLIGHT_BRUSH: AtomicIsize = AtomicIsize::new(0);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn apps_use_dark_mode() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide("AppsUseLightTheme");
    let mut use_light = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the registry buffers remain valid for the duration of the call.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut use_light as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    result.0 == 0 && use_light == 0
}

fn configure_native_menus(dark: bool) {
    // uxtheme exports the app-mode APIs by ordinal only. They are unavailable
    // on older Windows releases, where all calls below simply no-op.
    // SAFETY: uxtheme.dll is loaded for the process lifetime and ordinal 135
    // is queried as a pointer-sized resource identifier.
    let module = unsafe { LoadLibraryW(PCWSTR(wide("uxtheme.dll").as_ptr())) };
    let Ok(module) = module else {
        return;
    };
    // SAFETY: PCSTR values below are ordinal values, not dereferenced strings.
    let preferred = unsafe { GetProcAddress(module, PCSTR(135usize as *const u8)) };
    if let Some(preferred) = preferred {
        // SAFETY: ordinal 135 is SetPreferredAppMode on supported Windows 10/11.
        let set_preferred: unsafe extern "system" fn(i32) -> i32 =
            unsafe { std::mem::transmute(preferred) };
        // 1 = AllowDark, 2 = ForceDark, 3 = ForceLight.
        unsafe {
            set_preferred(if dark { 2 } else { 3 });
        }
    }
    // SAFETY: ordinal 136 is FlushMenuThemes on supported Windows releases.
    let flush = unsafe { GetProcAddress(module, PCSTR(136usize as *const u8)) };
    if let Some(flush) = flush {
        let flush: unsafe extern "system" fn() = unsafe { std::mem::transmute(flush) };
        unsafe {
            flush();
        }
    }
}

pub fn init() {
    let dark = apps_use_dark_mode();
    DARK.store(dark, Ordering::Relaxed);
    configure_native_menus(dark);
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn brush_or_system(
    color: u32,
    cached: &AtomicIsize,
    system: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX,
) -> HBRUSH {
    if !is_dark() {
        // SAFETY: system is a valid system-colour index.
        return unsafe { GetSysColorBrush(system) };
    }
    let raw = cached.load(Ordering::Acquire);
    if raw != 0 {
        return HBRUSH(raw as *mut core::ffi::c_void);
    }
    // SAFETY: the brush is process-owned and retained until Writely exits.
    let brush = unsafe { CreateSolidBrush(COLORREF(color)) };
    let raw = brush.0 as isize;
    match cached.compare_exchange(0, raw, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => brush,
        Err(existing) => HBRUSH(existing as *mut core::ffi::c_void),
    }
}

pub fn background_brush() -> HBRUSH {
    brush_or_system(DARK_WINDOW, &BACKGROUND_BRUSH, COLOR_WINDOW)
}

pub fn control_brush() -> HBRUSH {
    brush_or_system(DARK_CONTROL, &CONTROL_BRUSH, COLOR_WINDOW)
}

pub fn button_brush() -> HBRUSH {
    brush_or_system(DARK_CONTROL, &BUTTON_BRUSH, COLOR_BTNFACE)
}

pub fn highlight_brush() -> HBRUSH {
    brush_or_system(DARK_HIGHLIGHT, &HIGHLIGHT_BRUSH, COLOR_HIGHLIGHT)
}

pub fn window_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_WINDOW)
    } else {
        // SAFETY: COLOR_WINDOW is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_WINDOW) })
    }
}

pub fn control_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_CONTROL)
    } else {
        // SAFETY: COLOR_WINDOW is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_WINDOW) })
    }
}

pub fn text_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_TEXT)
    } else {
        // SAFETY: COLOR_WINDOWTEXT is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) })
    }
}

pub fn muted_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_MUTED_TEXT)
    } else {
        // SAFETY: COLOR_GRAYTEXT is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) })
    }
}

pub fn border_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_BORDER)
    } else {
        // SAFETY: COLOR_3DSHADOW is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_3DSHADOW) })
    }
}

pub fn highlight_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_HIGHLIGHT)
    } else {
        // SAFETY: COLOR_HIGHLIGHT is a valid system-colour index.
        COLORREF(unsafe { GetSysColor(COLOR_HIGHLIGHT) })
    }
}

pub fn error_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_ERROR)
    } else {
        COLORREF(0x001C_2BC4)
    }
}

pub fn insert_color() -> COLORREF {
    if is_dark() {
        COLORREF(DARK_INSERT)
    } else {
        COLORREF(0x0010_7C10)
    }
}

pub fn apply_window(window: HWND) {
    let dark = is_dark();
    let attribute: u32 = u32::from(dark);
    // SAFETY: window is live and attribute remains valid for the synchronous call.
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &attribute as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    let theme = wide(if dark {
        "DarkMode_Explorer"
    } else {
        "Explorer"
    });
    // SAFETY: window is live and the null-terminated theme outlives the call.
    let _ = unsafe { SetWindowTheme(window, PCWSTR(theme.as_ptr()), PCWSTR::null()) };
}
