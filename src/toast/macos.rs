use std::cell::RefCell;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSFont, NSPanel, NSProgressIndicator,
    NSProgressIndicatorStyle, NSScreen, NSStatusWindowLevel, NSTextField, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
};

use super::{ScreenRect, ToastProgress, ToastView};

const PAD: f64 = 12.0;
const CLOSE_SIZE: f64 = 20.0;
const BAR_HEIGHT: f64 = 12.0;
const BUTTON_WIDTH: f64 = 92.0;
const BUTTON_HEIGHT: f64 = 24.0;
const ROW_GAP: f64 = 8.0;

define_class!(
    // SAFETY: NSObject has no subclassing requirements and ToastTarget does not implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct ToastTarget;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for ToastTarget {}

    impl ToastTarget {
        #[unsafe(method(actionClicked:))]
        fn action_clicked(&self, _sender: Option<&AnyObject>) {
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

        #[unsafe(method(closeClicked:))]
        fn close_clicked(&self, _sender: Option<&AnyObject>) {
            super::on_close();
        }
    }
);

impl ToastTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject init signature is correct.
        unsafe { msg_send![super(this), init] }
    }
}

struct Toast {
    panel: Retained<NSPanel>,
    card: Retained<NSVisualEffectView>,
    title: Retained<NSTextField>,
    message: Retained<NSTextField>,
    bar: Retained<NSProgressIndicator>,
    action: Retained<NSButton>,
    close: Retained<NSButton>,
    _target: Retained<ToastTarget>,
    timer: Option<Retained<NSTimer>>,
    view: Option<ToastView>,
    visible: bool,
}

thread_local! {
    static TOAST: RefCell<Option<Toast>> = const { RefCell::new(None) };
}

fn ensure(mtm: MainThreadMarker) {
    if TOAST.with(|toast| toast.borrow().is_some()) {
        return;
    }
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(super::WIDTH, 100.0));
    // SAFETY: initWithContentRect:styleMask:backing:defer: is NSPanel's
    // designated initializer and mtm is the main thread.
    let panel: Retained<NSPanel> = unsafe {
        msg_send![
            NSPanel::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    // SAFETY: the panel is kept in TOAST; AppKit must not free it on close.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setBecomesKeyOnlyIfNeeded(true);
    panel.setLevel(NSStatusWindowLevel);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Transient,
    );
    panel.setHidesOnDeactivate(false);
    panel.setHasShadow(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));

    // SAFETY: initWithFrame: is the designated initializer and mtm is the main thread.
    let card = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    card.setMaterial(NSVisualEffectMaterial::Popover);
    card.setState(NSVisualEffectState::Active);
    card.setWantsLayer(true);
    // SAFETY: the card is layer-backed (above); layer is a CALayer or nil.
    unsafe {
        let card_obj: &AnyObject = &card;
        let layer: *mut AnyObject = msg_send![card_obj, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setCornerRadius: 10.0];
            let _: () = msg_send![layer, setMasksToBounds: true];
        }
    }

    let title = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    card.addSubview(&title);

    let message = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
    message.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    message.setPreferredMaxLayoutWidth(super::WIDTH - 2.0 * PAD);
    card.addSubview(&message);

    // SAFETY: initWithFrame: is the designated initializer and mtm is the main thread.
    let bar = NSProgressIndicator::initWithFrame(NSProgressIndicator::alloc(mtm), frame);
    bar.setStyle(NSProgressIndicatorStyle::Bar);
    bar.setMinValue(0.0);
    bar.setMaxValue(1.0);
    bar.setHidden(true);
    card.addSubview(&bar);

    let target = ToastTarget::new(mtm);
    let target_obj: &AnyObject = &target;
    // SAFETY: the target implements actionClicked: and lives in TOAST with the button.
    let action = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("Download"),
            Some(target_obj),
            Some(sel!(actionClicked:)),
            mtm,
        )
    };
    card.addSubview(&action);
    // SAFETY: the target implements closeClicked: and lives in TOAST with the button.
    let close = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("\u{2715}"),
            Some(target_obj),
            Some(sel!(closeClicked:)),
            mtm,
        )
    };
    close.setBordered(false);
    close.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    card.addSubview(&close);

    panel.setContentView(Some(&card));
    TOAST.with(|toast| {
        *toast.borrow_mut() = Some(Toast {
            panel,
            card,
            title,
            message,
            bar,
            action,
            close,
            _target: target,
            timer: None,
            view: None,
            visible: false,
        });
    });
}

fn fitting_height(field: &NSTextField, width: f64) -> f64 {
    let size = NSSize::new(width, 10_000.0);
    // SAFETY: sizeThatFits: is an NSControl method taking and returning NSSize.
    let fitted: NSSize = unsafe { msg_send![field, sizeThatFits: size] };
    fitted.height.ceil()
}

/// Lays out and fills the card; returns the panel height.
fn fill(toast: &mut Toast, view: &ToastView) -> f64 {
    let width = super::WIDTH;
    let inner = width - 2.0 * PAD;
    toast.title.setStringValue(&NSString::from_str(&view.title));
    toast
        .message
        .setStringValue(&NSString::from_str(&view.message));
    let color = if view.is_error {
        NSColor::systemRedColor()
    } else {
        NSColor::labelColor()
    };
    toast.message.setTextColor(Some(&color));
    let title_h = fitting_height(&toast.title, inner - CLOSE_SIZE).max(16.0);
    let message_h = fitting_height(&toast.message, inner);

    // Heights from the top, then flipped into AppKit's bottom-up frames.
    let mut used = PAD + title_h + 6.0 + message_h;
    let bar_top = if view.progress == ToastProgress::Hidden {
        None
    } else {
        used += ROW_GAP;
        let top = used;
        used += BAR_HEIGHT;
        Some(top)
    };
    let action_top = view.action.map(|_| {
        used += ROW_GAP;
        let top = used;
        used += BUTTON_HEIGHT;
        top
    });
    let height = used + PAD;
    let from_top = |top: f64, h: f64| height - top - h;

    toast.card.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width, height),
    ));
    toast.title.setFrame(NSRect::new(
        NSPoint::new(PAD, from_top(PAD, title_h)),
        NSSize::new(inner - CLOSE_SIZE, title_h),
    ));
    toast.close.setFrame(NSRect::new(
        NSPoint::new(
            width - PAD - CLOSE_SIZE + 4.0,
            from_top(PAD - 2.0, CLOSE_SIZE),
        ),
        NSSize::new(CLOSE_SIZE, CLOSE_SIZE),
    ));
    toast.message.setFrame(NSRect::new(
        NSPoint::new(PAD, from_top(PAD + title_h + 6.0, message_h)),
        NSSize::new(inner, message_h),
    ));
    match (bar_top, view.progress) {
        (Some(top), progress) => {
            toast.bar.setFrame(NSRect::new(
                NSPoint::new(PAD, from_top(top, BAR_HEIGHT)),
                NSSize::new(inner, BAR_HEIGHT),
            ));
            toast.bar.setHidden(false);
            match progress {
                ToastProgress::Fraction(fraction) => {
                    toast.bar.setIndeterminate(false);
                    toast.bar.setDoubleValue(fraction);
                }
                _ => {
                    toast.bar.setIndeterminate(true);
                    // SAFETY: the bar is a live NSProgressIndicator on the main thread.
                    unsafe { toast.bar.startAnimation(None) };
                }
            }
        }
        (None, _) => {
            // SAFETY: the bar is a live NSProgressIndicator on the main thread.
            unsafe { toast.bar.stopAnimation(None) };
            toast.bar.setHidden(true);
        }
    }
    match (action_top, view.action) {
        (Some(top), Some(action)) => {
            toast.action.setTitle(&NSString::from_str(action.label()));
            toast.action.setFrame(NSRect::new(
                NSPoint::new(width - PAD - BUTTON_WIDTH, from_top(top, BUTTON_HEIGHT)),
                NSSize::new(BUTTON_WIDTH, BUTTON_HEIGHT),
            ));
            toast.action.setHidden(false);
        }
        _ => toast.action.setHidden(true),
    }
    toast.view = Some(view.clone());
    height
}

/// Moves the panel next to the status-bar icon (AppKit coordinates).
fn place(toast: &Toast, height: f64, mtm: MainThreadMarker) {
    let screens = NSScreen::screens(mtm);
    if screens.count() == 0 {
        eprintln!("Writely: could not place the download notice: no screen found.");
        return;
    }
    let primary = screens.objectAtIndex(0);
    let primary_height = primary.frame().size.height;
    let scale = primary.backingScaleFactor().max(1.0);
    // tray-icon reports top-left-origin physical pixels.
    let anchor = super::tray_rect_physical().map(|r| ScreenRect {
        x: r.x / scale,
        y: r.y / scale,
        width: r.width / scale,
        height: r.height / scale,
    });
    if anchor.is_none() {
        super::log_position_fallback("macOS didn't report the menu bar icon position");
    }
    let probe = anchor
        .map(|a| NSPoint::new(a.x + a.width / 2.0, primary_height - (a.y + a.height / 2.0)))
        .unwrap_or(NSPoint::new(1.0, 1.0));
    let mut container = primary.clone();
    for index in 0..screens.count() {
        let screen = screens.objectAtIndex(index);
        let frame = screen.frame();
        if probe.x >= frame.origin.x
            && probe.x < frame.origin.x + frame.size.width
            && probe.y >= frame.origin.y
            && probe.y < frame.origin.y + frame.size.height
        {
            container = screen;
            break;
        }
    }
    let visible = container.visibleFrame();
    let work = ScreenRect {
        x: visible.origin.x,
        y: primary_height - (visible.origin.y + visible.size.height),
        width: visible.size.width,
        height: visible.size.height,
    };
    let (x, top) = super::place(anchor, work, super::WIDTH, height, super::GAP);
    toast.panel.setFrame_display(
        NSRect::new(
            NSPoint::new(x, primary_height - top - height),
            NSSize::new(super::WIDTH, height),
        ),
        true,
    );
}

fn start_timer(toast: &mut Toast) {
    if toast.timer.is_some() {
        return;
    }
    let block = block2::RcBlock::new(
        move |_timer: NonNull<NSTimer>| match super::current_view() {
            Some(view) => render(&view),
            None => hide(),
        },
    );
    // SAFETY: the block only touches main-thread state and runs on the main run loop.
    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_repeats_block(
            super::POLL_MS as f64 / 1000.0,
            true,
            &block,
        )
    };
    toast.timer = Some(timer);
}

pub fn show(view: &ToastView) {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("Writely: the download notice must be shown from the main thread.");
        return;
    };
    ensure(mtm);
    TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        let Some(toast) = borrowed.as_mut() else {
            return;
        };
        let height = fill(toast, view);
        place(toast, height, mtm);
        // NonactivatingPanel: never takes focus from the user's app.
        toast.panel.orderFrontRegardless();
        toast.visible = true;
        start_timer(toast);
    });
}

pub fn render(view: &ToastView) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        let Some(toast) = borrowed.as_mut() else {
            return;
        };
        if !toast.visible {
            return;
        }
        let old_height = toast.panel.frame().size.height;
        let height = fill(toast, view);
        if (height - old_height).abs() > 0.5 {
            place(toast, height, mtm);
        }
    });
}

pub fn hide() {
    TOAST.with(|toast| {
        let mut borrowed = toast.borrow_mut();
        let Some(toast) = borrowed.as_mut() else {
            return;
        };
        if let Some(timer) = toast.timer.take() {
            timer.invalidate();
        }
        // SAFETY: the bar is a live NSProgressIndicator on the main thread.
        unsafe { toast.bar.stopAnimation(None) };
        toast.panel.orderOut(None);
        toast.visible = false;
    });
}
