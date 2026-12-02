use std::cell::RefCell;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{Box as GtkBox, Button, Label, Orientation, ProgressBar, Window, WindowType};

use super::{ScreenRect, ToastProgress, ToastView};

struct Toast {
    window: Window,
    title: Label,
    message: Label,
    bar: ProgressBar,
    action: Button,
    action_kind: Option<super::ToastAction>,
    polling: bool,
}

thread_local! {
    static TOAST: RefCell<Option<Toast>> = const { RefCell::new(None) };
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn ensure() -> bool {
    if TOAST.with(|toast| toast.borrow().is_some()) {
        return true;
    }
    if !gtk::is_initialized() {
        if let Err(error) = gtk::init() {
            eprintln!(
                "Writely: could not show the download notice: GTK isn't available ({error})."
            );
            return false;
        }
    }
    let window = Window::new(WindowType::Popup);
    window.set_title("Writely");
    window.set_resizable(false);
    window.set_accept_focus(false);
    window.set_skip_taskbar_hint(true);
    window.set_keep_above(true);
    window.set_default_size(super::WIDTH as i32, -1);

    let outer = GtkBox::new(Orientation::Vertical, 6);
    outer.set_margin_top(10);
    outer.set_margin_bottom(10);
    outer.set_margin_start(12);
    outer.set_margin_end(12);
    outer.set_size_request(super::WIDTH as i32 - 24, -1);

    let header = GtkBox::new(Orientation::Horizontal, 6);
    let title = Label::new(None);
    title.set_halign(gtk::Align::Start);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    header.pack_start(&title, true, true, 0);
    let close = Button::with_label("\u{2715}");
    close.set_relief(gtk::ReliefStyle::None);
    close.set_can_focus(false);
    close.set_tooltip_text(Some("Close"));
    close.connect_clicked(|_| super::on_close());
    header.pack_end(&close, false, false, 0);
    outer.pack_start(&header, false, false, 0);

    let message = Label::new(None);
    message.set_halign(gtk::Align::Start);
    message.set_xalign(0.0);
    message.set_line_wrap(true);
    message.set_max_width_chars(40);
    outer.pack_start(&message, false, false, 0);

    let bar = ProgressBar::new();
    outer.pack_start(&bar, false, false, 0);

    let row = GtkBox::new(Orientation::Horizontal, 6);
    let action = Button::with_label("Download");
    action.set_can_focus(false);
    action.connect_clicked(|_| {
        let kind = TOAST.with(|toast| toast.borrow().as_ref().and_then(|t| t.action_kind));
        if let Some(kind) = kind {
            super::on_action(kind);
        }
    });
    row.pack_end(&action, false, false, 0);
    outer.pack_start(&row, false, false, 0);

    window.add(&outer);
    window.connect_destroy(|_| TOAST.with(|toast| *toast.borrow_mut() = None));
    TOAST.with(|toast| {
        *toast.borrow_mut() = Some(Toast {
            window,
            title,
            message,
            bar,
            action,
            action_kind: None,
            polling: false,
        });
    });
    true
}

pub fn render(view: &ToastView) {
    TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        let Some(toast) = borrowed.as_mut() else {
            return;
        };
        toast
            .title
            .set_markup(&format!("<b>{}</b>", escape_markup(&view.title)));
        if view.is_error {
            toast.message.set_markup(&format!(
                "<span foreground=\"red\">{}</span>",
                escape_markup(&view.message)
            ));
        } else {
            toast.message.set_text(&view.message);
        }
        match view.progress {
            ToastProgress::Hidden => toast.bar.hide(),
            ToastProgress::Fraction(fraction) => {
                toast.bar.set_fraction(fraction);
                toast.bar.show();
            }
            ToastProgress::Busy => {
                toast.bar.pulse();
                toast.bar.show();
            }
        }
        toast.action_kind = view.action;
        match view.action {
            Some(action) => {
                toast.action.set_label(action.label());
                toast.action.show();
            }
            None => toast.action.hide(),
        }
    });
}

fn work_area() -> Option<ScreenRect> {
    let display = gtk::gdk::Display::default()?;
    let monitor = display.primary_monitor().or_else(|| display.monitor(0))?;
    let area = monitor.workarea();
    Some(ScreenRect {
        x: area.x() as f64,
        y: area.y() as f64,
        width: area.width() as f64,
        height: area.height() as f64,
    })
}

fn position() {
    TOAST.with(|toast| {
        let borrowed = toast.borrow();
        let Some(toast) = borrowed.as_ref() else {
            return;
        };
        let Some(work) = work_area() else {
            eprintln!("Writely: could not place the download notice: no monitor found.");
            return;
        };
        // Linux tray protocols don't report where the icon is.
        super::log_position_fallback("the Linux tray doesn't report the icon position");
        let (_, height) = toast.window.preferred_height();
        let (x, y) = super::place(None, work, super::WIDTH, height as f64, super::GAP);
        toast.window.move_(x as i32, y as i32);
    });
}

fn start_polling() {
    let already = TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        match borrowed.as_mut() {
            Some(toast) => std::mem::replace(&mut toast.polling, true),
            None => true,
        }
    });
    if already {
        return;
    }
    gtk::glib::timeout_add_local(Duration::from_millis(super::POLL_MS as u64), || {
        let visible = TOAST.with(|toast| {
            toast
                .borrow()
                .as_ref()
                .map(|t| t.window.is_visible())
                .unwrap_or(false)
        });
        let view = if visible { super::current_view() } else { None };
        match view {
            Some(view) => {
                render(&view);
                gtk::glib::ControlFlow::Continue
            }
            None => {
                TOAST.with(|toast| {
                    if let Some(toast) = toast.borrow_mut().as_mut() {
                        toast.polling = false;
                    }
                });
                gtk::glib::ControlFlow::Break
            }
        }
    });
}

pub fn show(view: &ToastView) {
    if !ensure() {
        return;
    }
    TOAST.with(|toast| {
        if let Some(toast) = toast.borrow().as_ref() {
            toast.window.show_all();
        }
    });
    // show_all reveals every child; render hides the ones this view doesn't use.
    render(view);
    position();
    start_polling();
}

pub fn hide() {
    TOAST.with(|toast| {
        if let Some(toast) = toast.borrow().as_ref() {
            toast.window.hide();
        }
    });
}
