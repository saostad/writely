use tao::event_loop::EventLoopProxy;

use crate::providers::RewriteStyle;
use crate::text_access::CaretRect;
use crate::UserEvent;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Stores the event-loop proxy so the Replace button can send
/// `UserEvent::ReplaceClicked`. Call once at startup.
pub fn init(proxy: EventLoopProxy<UserEvent>) {
    #[cfg(target_os = "macos")]
    {
        macos::init(proxy);
    }
    #[cfg(target_os = "windows")]
    {
        windows::init(proxy);
    }
    #[cfg(target_os = "linux")]
    {
        linux::init(proxy);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = proxy;
    }
}

/// Prepares expensive platform UI state while Writely is idle. Non-Windows
/// platforms have no additional warm-up step today.
pub fn warm_up() {
    #[cfg(target_os = "windows")]
    windows::warm_up();
}

/// Shows the popup near the caret rectangle (top-left screen coords).
/// `is_error` renders the text in red; `show_button` shows Replace.
pub fn show_message(text: &str, is_error: bool, show_button: bool, caret: &CaretRect) {
    #[cfg(target_os = "macos")]
    {
        macos::show_message(text, is_error, show_button, caret);
    }
    #[cfg(target_os = "windows")]
    {
        windows::show_message(text, is_error, show_button, caret);
    }
    #[cfg(target_os = "linux")]
    {
        linux::show_message(text, is_error, show_button, caret);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (text, is_error, show_button, caret);
    }
}

/// Red error text with a Cancel + Retry footer (no style menu, no copy button).
pub fn show_error_with_retry(text: &str, caret: &CaretRect) {
    #[cfg(target_os = "macos")]
    {
        macos::show_error_with_retry(text, caret);
    }
    #[cfg(target_os = "windows")]
    {
        windows::show_error_with_retry(text, caret);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        show_message(text, true, false, caret);
    }
}

/// Shows the suggestion with the Cancel/Replace footer. Only used on Linux:
/// macOS and Windows show every suggestion through `show_tabbed`, while Linux
/// has no diff view and falls back to the plain suggestion text.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn show_suggestion(original: &str, suggestion: &str, caret: &CaretRect) {
    show_message(suggestion, false, true, caret);
    let _ = original;
}

/// The tabs of the suggestion popup: the grammar correction, one rewrite
/// style, or the user's own change description. macOS and Windows show them
/// in a menu button in the footer; Linux keeps today's single-view popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupTab {
    Correct,
    Rewrite(RewriteStyle),
    /// Never constructed on Linux: only the macOS/Windows popups have the input box.
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    Custom,
}

/// Which text box `show_input` shows: a compose box (no style menu) or a
/// describe-a-change box (with the style menu). macOS and Windows only.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    Compose,
    Change,
}

/// The body shown above the style menu: a word diff, or a plain message (with
/// an optional spinner while a rewrite loads).
pub enum TabContent<'a> {
    Diff {
        original: &'a str,
        suggestion: &'a str,
    },
    Message {
        text: &'a str,
        is_error: bool,
        loading: bool,
        retry: bool,
    },
}

/// Shows the popup with the style menu button showing `selected`. On Linux
/// this falls back to today's behaviour: `Diff` shows the suggestion,
/// `Message` shows plain text without the Replace button.
pub fn show_tabbed(selected: PopupTab, content: TabContent, caret: &CaretRect) {
    #[cfg(target_os = "macos")]
    {
        macos::show_tabbed(selected, content, caret);
    }
    #[cfg(target_os = "windows")]
    {
        windows::show_tabbed(selected, content, caret);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        match content {
            TabContent::Diff {
                original,
                suggestion,
            } => show_suggestion(original, suggestion, caret),
            TabContent::Message {
                text,
                is_error,
                loading,
                retry,
            } => {
                let _ = loading;
                let _ = retry;
                show_message(text, is_error, false, caret);
            }
        }
        let _ = selected;
    }
}

/// Shows the popup with an editable text box: `prefill` as its text and the
/// optional `note` (an error) above it in red. macOS and Windows only.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn show_input(kind: InputKind, prefill: &str, note: Option<&str>, caret: &CaretRect) {
    #[cfg(target_os = "macos")]
    {
        macos::show_input(kind, prefill, note, caret);
    }
    #[cfg(target_os = "windows")]
    {
        windows::show_input(kind, prefill, note, caret);
    }
}

/// Draft mode for composed text: the style menu's first item reads "Draft"
/// and the Replace button reads "Insert". Off restores "Fix grammar" and
/// "Replace". macOS and Windows only.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn set_draft_mode(draft: bool) {
    #[cfg(target_os = "macos")]
    {
        macos::set_draft_mode(draft);
    }
    #[cfg(target_os = "windows")]
    {
        windows::set_draft_mode(draft);
    }
}

pub fn hide() {
    #[cfg(target_os = "macos")]
    {
        macos::hide();
    }
    #[cfg(target_os = "windows")]
    {
        windows::hide();
    }
    #[cfg(target_os = "linux")]
    {
        linux::hide();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {}
}

/// Sets the primary (Replace) button's label: `"Copy"` for terminal
/// apps, `"Replace"` otherwise. Windows sets the button text; a no-op
/// on macOS and Linux.
pub fn set_primary_label(label: &str) {
    #[cfg(target_os = "windows")]
    {
        windows::set_primary_label(label);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = label;
    }
}

/// Swaps the copy icon button to a checkmark (`copied`) and back. macOS and
/// Windows only; a no-op elsewhere.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn set_copy_feedback(copied: bool) {
    #[cfg(target_os = "macos")]
    {
        macos::set_copy_feedback(copied);
    }
    #[cfg(target_os = "windows")]
    {
        windows::set_copy_feedback(copied);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = copied;
    }
}

/// Whether the copy icon button is visible: exactly when Replace is visible,
/// except when the primary button is already labelled "Copy".
/// Only the macOS/Windows popups call it; Linux keeps the Check text window.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub fn shows_copy_button(replace_visible: bool, primary_label: &str) -> bool {
    replace_visible && primary_label != "Copy"
}

/// Whether the popup's input box currently holds keyboard focus: true on
/// Windows while the user types in our own box (so caret events from our
/// focus switch don't dismiss it). Always false elsewhere.
pub fn input_has_focus() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::input_has_focus()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn focus_handoff_recent() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::focus_handoff_recent()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
pub fn record_replacement_handoff() {
    windows::record_replacement_handoff();
}

#[cfg(not(target_os = "windows"))]
pub fn record_replacement_handoff() {}

pub fn is_visible() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::is_visible()
    }
    #[cfg(target_os = "windows")]
    {
        windows::is_visible()
    }
    #[cfg(target_os = "linux")]
    {
        linux::is_visible()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::shows_copy_button;

    #[test]
    fn copy_button_shows_with_replace_unless_primary_is_copy() {
        assert!(shows_copy_button(true, "Replace"));
        assert!(!shows_copy_button(true, "Copy"));
        assert!(!shows_copy_button(false, "Replace"));
    }
}
