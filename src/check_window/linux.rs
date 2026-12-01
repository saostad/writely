use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;
use gtk::{
    Box as GtkBox, Button, Label, Orientation, PolicyType, ScrolledWindow, TextBuffer, TextTag,
    TextView, Window, WindowType, WrapMode,
};
use tao::event_loop::EventLoopProxy;

use crate::UserEvent;

static PROXY: OnceLock<EventLoopProxy<UserEvent>> = OnceLock::new();

struct CheckState {
    window: Window,
    input: TextView,
    result: TextView,
    changed_tag: TextTag,
    check_button: Button,
    copy_button: Button,
    status: Label,
    generation: u64,
    original: String,
    suggestion: Option<String>,
    /// A check is running, so its partials may be shown; cleared when the
    /// final result is shown so a late partial can't replace it.
    in_flight: bool,
}

thread_local! {
    static STATE: RefCell<Option<CheckState>> = const { RefCell::new(None) };
}

pub fn init(proxy: EventLoopProxy<UserEvent>) {
    if PROXY.set(proxy).is_err() {
        // Keep the first proxy installed for this process.
    }
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn set_status(status: &Label, text: &str, is_error: bool) {
    if is_error {
        status.set_markup(&format!(
            "<span foreground=\"red\">{}</span>",
            escape_markup(text)
        ));
    } else {
        status.set_text(text);
    }
}

/// Runs `f` on the open window's state, if the window is still open.
fn with_state(f: impl FnOnce(&CheckState)) {
    STATE.with(|state| {
        if let Some(st) = state.borrow().as_ref() {
            f(st);
        }
    });
}

fn input_text(state: &CheckState) -> Option<String> {
    let buffer = state.input.buffer()?;
    let (start, end) = (buffer.start_iter(), buffer.end_iter());
    Some(buffer.text(&start, &end, false)?.to_string())
}

/// Shows `suggestion` with inserted words in bold on a light highlight. Deletions
/// from the original are not part of the suggestion and are skipped.
fn render_suggestion(buffer: &TextBuffer, changed: &TextTag, original: &str, suggestion: &str) {
    buffer.set_text("");
    let mut end = buffer.end_iter();
    for op in crate::diff::diff_words(original, suggestion) {
        match op {
            crate::diff::DiffOp::Equal(text) => buffer.insert(&mut end, &text),
            crate::diff::DiffOp::Insert(text) => {
                // Inserting invalidates existing iters, so re-derive them
                // from char offsets afterwards instead of reusing `end`.
                let offset = end.offset();
                buffer.insert(&mut end, &text);
                let start = buffer.iter_at_offset(offset);
                let tagged_end = buffer.iter_at_offset(offset + text.chars().count() as i32);
                buffer.apply_tag(changed, &start, &tagged_end);
            }
            crate::diff::DiffOp::Delete(_) => {}
        }
    }
}

/// Validates the input, loads the settings and key like the click flow, and
/// runs the provider call in a worker thread. Never logs the key or the text.
fn on_check() {
    let Some(raw) = STATE.with(|state| state.borrow().as_ref().and_then(input_text)) else {
        return;
    };
    let trimmed = match crate::check_text::validate_input(&raw) {
        Ok(trimmed) => trimmed,
        Err(message) => {
            with_state(|st| set_status(&st.status, &message, true));
            return;
        }
    };
    let app_settings = match crate::config::load_settings() {
        Ok(app_settings) => app_settings,
        Err(error) => {
            with_state(|st| set_status(&st.status, &error, true));
            return;
        }
    };
    if app_settings.current_model().is_empty() {
        with_state(|st| {
            set_status(
                &st.status,
                "Choose a model first: click the Writely menu-bar icon › Settings…",
                true,
            );
        });
        return;
    }
    // Providers that need no key run locally; the others read the
    // selected provider's key from the keychain (never shown or logged).
    let key: Option<String> = if app_settings.provider.needs_key() {
        match crate::settings::load_api_key_for(app_settings.provider) {
            Ok(key) => key,
            Err(error) => {
                with_state(|st| set_status(&st.status, &error, true));
                return;
            }
        }
    } else {
        None
    };
    if key.is_none() && app_settings.provider.needs_key() {
        with_state(|st| {
            set_status(
                &st.status,
                &format!(
                    "Add your {} API key first: click the Writely menu-bar icon › Settings…",
                    app_settings.provider.display_name()
                ),
                true,
            );
        });
        return;
    }
    let Some(worker_proxy) = PROXY.get().cloned() else {
        with_state(|st| {
            set_status(
                &st.status,
                "Could not check the text: the app event channel is not ready.",
                true,
            );
        });
        return;
    };
    // A new check invalidates any in-flight request; stale replies are dropped.
    let my_generation = STATE.with(|state| {
        let mut borrowed = state.borrow_mut();
        let st = borrowed.as_mut()?;
        st.generation = st.generation.wrapping_add(1);
        st.original = trimmed.clone();
        st.suggestion = None;
        st.in_flight = true;
        st.check_button.set_sensitive(false);
        st.copy_button.set_sensitive(false);
        if let Some(buffer) = st.result.buffer() {
            buffer.set_text("");
        }
        set_status(&st.status, "Checking…", false);
        Some(st.generation)
    });
    let Some(my_generation) = my_generation else {
        return;
    };
    if let Err(error) = std::thread::Builder::new()
        .name("writely-suggest".to_string())
        .spawn(move || {
            // The key lives only in this thread's request; it is never
            // logged or put in an error.
            let partial_proxy = worker_proxy.clone();
            let mut partials = crate::PartialLimiter::new();
            let result = crate::providers::suggest_stream(
                &app_settings,
                key.as_deref(),
                &trimmed,
                &mut |text| {
                    crate::send_partial(
                        &partial_proxy,
                        &mut partials,
                        my_generation,
                        crate::PartialKind::TextCheck,
                        text,
                    );
                },
            );
            if let Err(error) = worker_proxy.send_event(UserEvent::TextCheckResult {
                generation: my_generation,
                result,
            }) {
                eprintln!("Writely: could not deliver the text check result: {error}");
            }
        })
    {
        STATE.with(|state| {
            if let Some(st) = state.borrow_mut().as_mut() {
                st.in_flight = false;
                st.check_button.set_sensitive(true);
                set_status(
                    &st.status,
                    &format!("Could not check the text: {error}"),
                    true,
                );
            }
        });
    }
}

/// Clears the input, result and status. An in-flight reply becomes stale and
/// is dropped when it arrives.
fn on_clear() {
    STATE.with(|state| {
        if let Some(st) = state.borrow_mut().as_mut() {
            st.generation = st.generation.wrapping_add(1);
            st.original.clear();
            st.suggestion = None;
            st.in_flight = false;
            if let Some(buffer) = st.input.buffer() {
                buffer.set_text("");
            }
            if let Some(buffer) = st.result.buffer() {
                buffer.set_text("");
            }
            st.check_button.set_sensitive(true);
            st.copy_button.set_sensitive(false);
            set_status(&st.status, "", false);
            st.input.grab_focus();
        }
    });
}

fn on_copy() {
    with_state(|st| {
        let Some(suggestion) = st.suggestion.clone() else {
            return;
        };
        let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        clipboard.set_text(&suggestion);
        set_status(&st.status, "Copied. Paste it where you need it.", false);
    });
}

pub fn handle_result(generation: u64, result: Result<String, String>) {
    STATE.with(|state| {
        let mut borrowed = state.borrow_mut();
        // Drop late replies: the window was closed, or a newer Check or Clear
        // happened.
        let Some(st) = borrowed.as_mut() else {
            return;
        };
        if generation != st.generation {
            return;
        }
        st.in_flight = false;
        st.check_button.set_sensitive(true);
        match result {
            Err(error) => set_status(&st.status, &error, true),
            Ok(suggestion) => {
                match crate::check_text::outcome_for_suggestion(suggestion, &st.original) {
                    crate::check_text::CheckOutcome::Suggestion(text) => {
                        if let Some(buffer) = st.result.buffer() {
                            render_suggestion(&buffer, &st.changed_tag, &st.original, &text);
                        }
                        st.suggestion = Some(text);
                        st.copy_button.set_sensitive(true);
                        set_status(&st.status, "", false);
                    }
                    outcome => {
                        if let Some(buffer) = st.result.buffer() {
                            buffer.set_text("");
                        }
                        st.suggestion = None;
                        st.copy_button.set_sensitive(false);
                        if let Some(message) = crate::check_text::outcome_message(&outcome) {
                            set_status(&st.status, message, false);
                        }
                    }
                }
            }
        }
    });
}

/// Shows a streamed partial in the result buffer, keeping the status
/// "Checking…". Dropped when the window was closed, a newer Check or Clear
/// happened, or the final result was already shown.
pub fn show_partial(generation: u64, text: &str) {
    STATE.with(|state| {
        let borrowed = state.borrow();
        let Some(st) = borrowed.as_ref() else {
            return;
        };
        if generation != st.generation || !st.in_flight {
            return;
        }
        if let Some(buffer) = st.result.buffer() {
            buffer.set_text(text);
        }
        set_status(&st.status, "Checking…", false);
    });
}

pub fn show() -> Result<(), String> {
    if let Err(error) = gtk::init() {
        // GTK may already be initialised by the tray/event-loop stack; only
        // fail when there is no usable display at all.
        eprintln!("Writely: GTK initialisation note on Linux: {error}");
        if !gtk::is_initialized() {
            return Err(format!("Could not open the Check text window: {error}"));
        }
    }

    let already_open = STATE.with(|state| state.borrow().is_some());
    if already_open {
        STATE.with(|state| {
            if let Some(st) = state.borrow().as_ref() {
                st.window.present();
                st.input.grab_focus();
            }
        });
        return Ok(());
    }

    let window = Window::new(WindowType::Toplevel);
    window.set_title("Writely — Check text");
    window.set_default_size(560, 520);
    window.set_resizable(true);

    let container = GtkBox::new(Orientation::Vertical, 8);
    container.set_margin_top(16);
    container.set_margin_bottom(16);
    container.set_margin_start(20);
    container.set_margin_end(20);

    let input_label = Label::new(Some("Paste or type the text you want to check:"));
    input_label.set_halign(gtk::Align::Start);
    container.pack_start(&input_label, false, false, 0);

    let input_view = TextView::new();
    input_view.set_wrap_mode(WrapMode::Word);
    input_view.set_editable(true);
    let input_scroll = ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    input_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    input_scroll.set_min_content_height(120);
    input_scroll.add(&input_view);
    container.pack_start(&input_scroll, true, true, 0);

    let button_row = GtkBox::new(Orientation::Horizontal, 8);
    let check_button = Button::with_label("Check");
    check_button.set_tooltip_text(Some("Check the text above (Ctrl+Enter)"));
    let clear_button = Button::with_label("Clear");
    button_row.pack_start(&check_button, false, false, 0);
    button_row.pack_start(&clear_button, false, false, 0);
    container.pack_start(&button_row, false, false, 0);

    let status_label = Label::new(None);
    status_label.set_halign(gtk::Align::Start);
    status_label.set_line_wrap(true);
    container.pack_start(&status_label, false, false, 0);

    let result_label = Label::new(Some("Suggestion:"));
    result_label.set_halign(gtk::Align::Start);
    container.pack_start(&result_label, false, false, 0);

    let result_view = TextView::new();
    result_view.set_wrap_mode(WrapMode::Word);
    result_view.set_editable(false);
    let result_scroll = ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    result_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    result_scroll.set_min_content_height(120);
    result_scroll.add(&result_view);
    container.pack_start(&result_scroll, true, true, 0);

    let copy_row = GtkBox::new(Orientation::Horizontal, 8);
    let copy_button = Button::with_label("Copy suggestion");
    copy_button.set_sensitive(false);
    copy_row.pack_start(&copy_button, false, false, 0);
    container.pack_start(&copy_row, false, false, 0);

    // Bold on a light highlight for the inserted words in the suggestion view.
    let changed_tag = TextTag::new(Some("writely-changed"));
    changed_tag.set_weight(gtk::pango::Weight::Bold.into_glib());
    changed_tag.set_background(Some("#fff3b0"));
    changed_tag.set_foreground(Some("#1a1a1a"));
    if let Some(buffer) = result_view.buffer() {
        if let Some(table) = buffer.tag_table() {
            table.add(&changed_tag);
        }
    }

    check_button.connect_clicked(|_| on_check());
    clear_button.connect_clicked(|_| on_clear());
    copy_button.connect_clicked(|_| on_copy());
    input_view.connect_key_press_event(|_, event| {
        use gtk::gdk::keys::constants::{KP_Enter, Return};
        let key = event.keyval();
        if (key == Return || key == KP_Enter)
            && event.state().contains(gtk::gdk::ModifierType::CONTROL_MASK)
        {
            on_check();
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    window.connect_key_press_event(|window, event| {
        if event.keyval() == gtk::gdk::keys::constants::Escape {
            window.close();
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    window.connect_destroy(|_| {
        STATE.with(|state| {
            *state.borrow_mut() = None;
        });
    });

    window.add(&container);
    STATE.with(|state| {
        *state.borrow_mut() = Some(CheckState {
            window: window.clone(),
            input: input_view.clone(),
            result: result_view.clone(),
            changed_tag,
            check_button,
            copy_button,
            status: status_label,
            generation: 0,
            original: String::new(),
            suggestion: None,
            in_flight: false,
        });
    });
    window.show_all();
    window.present();
    input_view.grab_focus();
    Ok(())
}

#[cfg(test)]
mod tests {
    use gtk::prelude::*;

    use super::render_suggestion;

    #[test]
    fn inserted_words_carry_the_changed_tag() {
        // TextTagTable/TextBuffer panic without gtk::init(), and init needs a
        // display; where there is none (headless CI) there is nothing
        // meaningful to assert, so skip instead of faking the check.
        if gtk::init().is_err() {
            eprintln!("skipping changed-tag test: gtk::init() failed (no display)");
            return;
        }
        let table = gtk::TextTagTable::new();
        let changed = gtk::TextTag::new(Some("writely-changed"));
        table.add(&changed);
        // TextBuffer needs no display, so this runs headless without gtk::init().
        let buffer = gtk::TextBuffer::new(Some(&table));
        render_suggestion(&buffer, &changed, "I goes home", "I went home");
        let (start, end) = (buffer.start_iter(), buffer.end_iter());
        let text = buffer
            .text(&start, &end, false)
            .map(|s| s.to_string())
            .unwrap_or_default();
        assert_eq!(text, "I went home");
        assert!(buffer.iter_at_offset(2).has_tag(&changed));
        assert!(!buffer.iter_at_offset(0).has_tag(&changed));
    }
}
