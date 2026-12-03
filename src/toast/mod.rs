//! A small notice that opens next to the Writely tray icon when the user
//! picks an "On this computer" model. It shows whether the model is ready,
//! a Download button when it isn't, and a progress bar while it downloads.
//!
//! The platform files only draw: `view_for` decides the text, the bar and the
//! button, `place` decides where the window goes, and `on_action` runs the
//! button. Each platform polls `current_view` on a timer while it is shown,
//! the same way the Settings window polls the install phase.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::config::{AppSettings, LocalModelId};
use crate::local::install::{self, InstallPhase};
use crate::local::{catalog, download};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Logical width of the notice on every platform.
pub(crate) const WIDTH: f64 = 320.0;
/// Logical gap between the notice and the tray icon or the screen edge.
pub(crate) const GAP: f64 = 8.0;
/// How often the shown notice re-reads the download progress, in ms.
pub(crate) const POLL_MS: u32 = 200;

/// What the one button on the notice does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastAction {
    Download,
    Cancel,
    Retry,
}

impl ToastAction {
    pub fn label(self) -> &'static str {
        match self {
            ToastAction::Download => "Download",
            ToastAction::Cancel => "Cancel",
            ToastAction::Retry => "Retry",
        }
    }
}

/// The bar under the message.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToastProgress {
    Hidden,
    /// 0.0 ..= 1.0.
    Fraction(f64),
    /// Busy with no known amount (checking or unpacking).
    Busy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToastView {
    pub title: String,
    pub message: String,
    pub is_error: bool,
    pub progress: ToastProgress,
    pub action: Option<ToastAction>,
}

/// The notice's content for one model, install phase and readiness.
/// `note` is an error from the last button press (for example, a download
/// already running), shown until the phase moves on.
pub fn view_for(
    model: LocalModelId,
    phase: &InstallPhase,
    ready: bool,
    note: Option<&str>,
) -> ToastView {
    let file = catalog::model_file(model);
    let title = file.label.to_string();
    let base = |message: String, progress, action, is_error| ToastView {
        title: title.clone(),
        message,
        is_error,
        progress,
        action,
    };
    match phase {
        InstallPhase::Downloading { what, done, total } => {
            let fraction = if *total == 0 {
                0.0
            } else {
                (*done as f64 / *total as f64).clamp(0.0, 1.0)
            };
            base(
                format!(
                    "Downloading {what}: {}% ({} of {})",
                    (fraction * 100.0).floor() as u64,
                    download::human_size(*done),
                    download::human_size(*total)
                ),
                ToastProgress::Fraction(fraction),
                Some(ToastAction::Cancel),
                false,
            )
        }
        InstallPhase::Verifying { what } => base(
            format!("Checking the download of {what}…"),
            ToastProgress::Busy,
            Some(ToastAction::Cancel),
            false,
        ),
        InstallPhase::Unpacking => base(
            "Unpacking the llama.cpp helper…".to_string(),
            ToastProgress::Busy,
            None,
            false,
        ),
        InstallPhase::Failed(msg) if msg == "Download cancelled." => base(
            "Download cancelled.".to_string(),
            ToastProgress::Hidden,
            Some(ToastAction::Download),
            false,
        ),
        InstallPhase::Failed(msg) => base(
            format!("Download failed: {msg}"),
            ToastProgress::Hidden,
            Some(ToastAction::Retry),
            true,
        ),
        InstallPhase::Idle => {
            if let Some(note) = note {
                base(
                    note.to_string(),
                    ToastProgress::Hidden,
                    Some(ToastAction::Retry),
                    true,
                )
            } else if ready {
                base(
                    "Ready. It runs on this computer; your text doesn't leave it.".to_string(),
                    ToastProgress::Hidden,
                    None,
                    false,
                )
            } else {
                base(
                    format!(
                        "Not downloaded yet ({} download). Nothing is downloaded until you click Download.",
                        download::human_size(file.size)
                    ),
                    ToastProgress::Hidden,
                    Some(ToastAction::Download),
                    false,
                )
            }
        }
    }
}

/// A rectangle in top-left-origin screen coordinates (one unit system per
/// call: physical pixels on Windows, points on macOS and Linux).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the notice's top-left corner goes. Next to the tray icon when its
/// position is known: above it when the icon is in the lower half of the
/// work area (a bottom taskbar), below it otherwise (a top menu bar or panel),
/// centred on the icon and kept inside the work area. Without an icon
/// position, in the bottom-right corner of the work area.
pub fn place(
    anchor: Option<ScreenRect>,
    work: ScreenRect,
    width: f64,
    height: f64,
    gap: f64,
) -> (f64, f64) {
    let clamp = |value: f64, low: f64, high: f64| value.max(low).min(high.max(low));
    let max_x = work.x + work.width - width - gap;
    let max_y = work.y + work.height - height - gap;
    match anchor {
        Some(icon) => {
            let x = clamp(icon.x + icon.width / 2.0 - width / 2.0, work.x + gap, max_x);
            let icon_middle = icon.y + icon.height / 2.0;
            let y = if icon_middle > work.y + work.height / 2.0 {
                icon.y - gap - height
            } else {
                icon.y + icon.height + gap
            };
            (x, clamp(y, work.y + gap, max_y))
        }
        None => (max_x.max(work.x), max_y.max(work.y)),
    }
}

struct ToastState {
    model: LocalModelId,
    note: Option<String>,
}

thread_local! {
    static STATE: RefCell<Option<ToastState>> = const { RefCell::new(None) };
    static TRAY: RefCell<Option<tray_icon::TrayIcon>> = const { RefCell::new(None) };
}

static FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

/// Keeps a handle on the tray icon so the notice can sit next to it. Call on
/// the main thread once the icon exists.
pub fn set_tray(tray: tray_icon::TrayIcon) {
    TRAY.with(|slot| *slot.borrow_mut() = Some(tray));
}

/// The tray icon's rectangle in physical pixels, when the system reports it
/// (Windows and macOS; Linux tray protocols don't).
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn tray_rect_physical() -> Option<ScreenRect> {
    let rect = TRAY.with(|slot| slot.borrow().as_ref().and_then(|tray| tray.rect()))?;
    if rect.size.width == 0 || rect.size.height == 0 {
        return None;
    }
    Some(ScreenRect {
        x: rect.position.x,
        y: rect.position.y,
        width: rect.size.width as f64,
        height: rect.size.height as f64,
    })
}

/// Logs, once per run, that the icon position is unknown and the notice goes
/// to the screen corner instead.
pub(crate) fn log_position_fallback(reason: &str) {
    if !FALLBACK_LOGGED.swap(true, Ordering::SeqCst) {
        eprintln!(
            "Writely: warning fallback=true what=\"place the download notice next to the tray icon\" why=\"{reason}\" used=\"bottom-right corner of the screen\""
        );
    }
}

/// Shows the notice for `model` next to the tray icon, replacing whatever it
/// showed before.
pub fn show_for_model(model: LocalModelId) {
    STATE.with(|state| {
        *state.borrow_mut() = Some(ToastState { model, note: None });
    });
    if let Some(view) = current_view() {
        platform_show(&view);
    }
}

/// Prompts a Local provider user to install its selected model when needed.
pub fn show_download_if_needed(settings: &AppSettings) {
    if settings.provider == crate::config::Provider::Local && !install::local_ready(settings) {
        show_for_model(settings.local_model);
    }
}

/// The content to draw now, or `None` once the notice was closed.
pub(crate) fn current_view() -> Option<ToastView> {
    let (model, note) = STATE.with(|state| {
        state
            .borrow()
            .as_ref()
            .map(|toast| (toast.model, toast.note.clone()))
    })?;
    let phase = install::install_phase();
    if !matches!(phase, InstallPhase::Idle) {
        // A new phase replaces any note from the last button press.
        STATE.with(|state| {
            if let Some(toast) = state.borrow_mut().as_mut() {
                toast.note = None;
            }
        });
    }
    let note = if matches!(phase, InstallPhase::Idle) {
        note
    } else {
        None
    };
    Some(view_for(
        model,
        &phase,
        install::model_ready(model) && install::runtime_ready(),
        note.as_deref(),
    ))
}

/// Runs the notice's button, then redraws it.
pub(crate) fn on_action(action: ToastAction) {
    let Some(model) = STATE.with(|state| state.borrow().as_ref().map(|toast| toast.model)) else {
        return;
    };
    match action {
        ToastAction::Download | ToastAction::Retry => {
            let on_change = Arc::new(move || {
                if matches!(install::install_phase(), InstallPhase::Idle)
                    && install::runtime_ready()
                    && install::model_ready(model)
                {
                    crate::local::lifecycle::settings_changed();
                }
            });
            if let Err(error) = install::start_install(model, on_change) {
                eprintln!("Writely: could not start the model download from the notice: {error}");
                STATE.with(|state| {
                    if let Some(toast) = state.borrow_mut().as_mut() {
                        toast.note = Some(error);
                    }
                });
            }
        }
        ToastAction::Cancel => install::cancel_install(),
    }
    if let Some(view) = current_view() {
        platform_render(&view);
    }
}

/// The close button: forgets the model and hides the notice. A running
/// download keeps going; Settings still shows it.
pub(crate) fn on_close() {
    STATE.with(|state| *state.borrow_mut() = None);
    platform_hide();
}

fn platform_show(view: &ToastView) {
    #[cfg(target_os = "windows")]
    windows::show(view);
    #[cfg(target_os = "macos")]
    macos::show(view);
    #[cfg(target_os = "linux")]
    linux::show(view);
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let _ = view;
}

fn platform_render(view: &ToastView) {
    #[cfg(target_os = "windows")]
    windows::render(view);
    #[cfg(target_os = "macos")]
    macos::render(view);
    #[cfg(target_os = "linux")]
    linux::render(view);
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let _ = view;
}

fn platform_hide() {
    #[cfg(target_os = "windows")]
    windows::hide();
    #[cfg(target_os = "macos")]
    macos::hide();
    #[cfg(target_os = "linux")]
    linux::hide();
}

#[cfg(test)]
mod tests {
    use super::*;

    const LFM: LocalModelId = LocalModelId::Lfm3_1_7B;

    #[test]
    fn idle_not_ready_offers_download_with_size() {
        let view = view_for(LFM, &InstallPhase::Idle, false, None);
        assert_eq!(view.title, "LFM3 1.7B — Liquid AI, for testing");
        assert!(view.message.contains("1.0 GB download"), "{}", view.message);
        assert_eq!(view.action, Some(ToastAction::Download));
        assert_eq!(view.progress, ToastProgress::Hidden);
        assert!(!view.is_error);
    }

    #[test]
    fn idle_ready_has_no_button() {
        let view = view_for(LFM, &InstallPhase::Idle, true, None);
        assert!(view.message.starts_with("Ready."));
        assert_eq!(view.action, None);
    }

    #[test]
    fn downloading_shows_fraction_percent_and_cancel() {
        let phase = InstallPhase::Downloading {
            what: "LFM3".to_string(),
            done: 250,
            total: 1000,
        };
        let view = view_for(LFM, &phase, false, None);
        assert_eq!(view.progress, ToastProgress::Fraction(0.25));
        assert!(
            view.message.starts_with("Downloading LFM3: 25% ("),
            "{}",
            view.message
        );
        assert_eq!(view.action, Some(ToastAction::Cancel));
    }

    #[test]
    fn downloading_with_unknown_total_is_zero_not_nan() {
        let phase = InstallPhase::Downloading {
            what: "x".to_string(),
            done: 5,
            total: 0,
        };
        assert_eq!(
            view_for(LFM, &phase, false, None).progress,
            ToastProgress::Fraction(0.0)
        );
    }

    #[test]
    fn verifying_and_unpacking_are_busy() {
        let verifying = InstallPhase::Verifying {
            what: "x".to_string(),
        };
        assert_eq!(
            view_for(LFM, &verifying, false, None).progress,
            ToastProgress::Busy
        );
        let unpacking = view_for(LFM, &InstallPhase::Unpacking, false, None);
        assert_eq!(unpacking.progress, ToastProgress::Busy);
        assert_eq!(unpacking.action, None);
    }

    #[test]
    fn failure_is_red_with_retry_and_cancel_is_not() {
        let failed = view_for(
            LFM,
            &InstallPhase::Failed("disk full".to_string()),
            false,
            None,
        );
        assert!(failed.is_error);
        assert_eq!(failed.message, "Download failed: disk full");
        assert_eq!(failed.action, Some(ToastAction::Retry));
        let cancelled = view_for(
            LFM,
            &InstallPhase::Failed("Download cancelled.".to_string()),
            false,
            None,
        );
        assert!(!cancelled.is_error);
        assert_eq!(cancelled.action, Some(ToastAction::Download));
    }

    #[test]
    fn note_shows_as_error_when_idle() {
        let view = view_for(LFM, &InstallPhase::Idle, true, Some("busy"));
        assert!(view.is_error);
        assert_eq!(view.message, "busy");
        assert_eq!(view.action, Some(ToastAction::Retry));
    }

    const WORK: ScreenRect = ScreenRect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1040.0,
    };

    #[test]
    fn bottom_taskbar_icon_puts_notice_above_it() {
        let icon = ScreenRect {
            x: 1700.0,
            y: 1048.0,
            width: 24.0,
            height: 24.0,
        };
        let (x, y) = place(Some(icon), WORK, 320.0, 100.0, 8.0);
        assert_eq!(x, 1712.0 - 160.0);
        assert_eq!(y, 1040.0 - 8.0 - 100.0); // kept inside the work area
    }

    #[test]
    fn top_menu_bar_icon_puts_notice_below_it() {
        let work = ScreenRect {
            x: 0.0,
            y: 25.0,
            width: 1440.0,
            height: 875.0,
        };
        let icon = ScreenRect {
            x: 1400.0,
            y: 0.0,
            width: 22.0,
            height: 24.0,
        };
        let (x, y) = place(Some(icon), work, 320.0, 100.0, 8.0);
        // x is clamped to the right edge. 8 below the icon is 32, but the
        // notice keeps 8 inside the work area.
        assert_eq!(x, 1440.0 - 320.0 - 8.0);
        assert_eq!(y, 33.0);
    }

    #[test]
    fn unknown_icon_uses_bottom_right_corner() {
        let (x, y) = place(None, WORK, 320.0, 100.0, 8.0);
        assert_eq!((x, y), (1920.0 - 328.0, 1040.0 - 108.0));
    }

    #[test]
    fn notice_never_starts_left_of_or_above_a_tiny_work_area() {
        let tiny = ScreenRect {
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 80.0,
        };
        let (x, y) = place(None, tiny, 320.0, 100.0, 8.0);
        assert!(x >= 100.0 && y >= 50.0);
    }
}
