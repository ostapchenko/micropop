//! What controls are built on: a closure that runs when one is used.

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBox, NSBoxType, NSButton, NSCellImagePosition, NSColor, NSControl, NSFont,
    NSImageSymbolConfiguration, NSImageView, NSTextField, NSTitlePosition, NSView,
};

use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSObject, NSPoint, NSString,
    ns_string,
};

use super::tip::{Side, Tip};
use super::{name, symbol};

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Target does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    pub(super) struct Target;

    impl Target {
        #[unsafe(method(use:))]
        fn used(&self, _sender: &NSControl) {
            (self.ivars())();
        }

        #[unsafe(method(notified:))]
        fn notified(&self, _notification: &NSNotification) {
            (self.ivars())();
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, on_use: impl Fn() + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Box::new(on_use));
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    /// Runs `on_post` whenever this control posts this notification, for as long as the target
    /// lives.
    pub(super) fn of_notification(
        mtm: MainThreadMarker,
        name: &NSNotificationName,
        control: &NSControl,
        on_post: impl Fn() + 'static,
    ) -> Retained<Self> {
        let this = Self::new(mtm, on_post);
        // SAFETY: the target implements `notified:` with a notification. macOS forgets an
        // observer by itself once it is gone.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &this,
                sel!(notified:),
                Some(name),
                Some(control),
            );
        }
        this
    }

    /// Runs `on_use` whenever this control is used, for as long as the target lives.
    pub(super) fn of(
        mtm: MainThreadMarker,
        control: &NSControl,
        on_use: impl Fn() + 'static,
    ) -> Retained<Self> {
        let this = Self::new(mtm, on_use);
        // SAFETY: the target implements `use:` with a sender. Controls hold it weakly.
        unsafe {
            control.setTarget(Some(&this));
            control.setAction(Some(sel!(use:)));
        }
        this
    }
}

/// A button whose action is made when it is clicked.
pub(super) struct ComputedButton {
    view: Retained<NSButton>,
    _target: Retained<Target>,
}

impl ComputedButton {
    pub(super) fn new(mtm: MainThreadMarker, title: &str, on_click: impl Fn() + 'static) -> Self {
        // SAFETY: there is no target or action yet, so nothing is required of them.
        let view = unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str(title), None, None, mtm)
        };
        let target = Target::of(mtm, &view, on_click);
        Self {
            view,
            _target: target,
        }
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSButton {
        &self.view
    }
}

/// Seconds until a symbol says what it is for.
const TIP_DELAY: f64 = 0.35;

/// A button that is only a symbol, and says what it is for under the mouse.
pub(super) struct IconButton {
    button: ComputedButton,
    tip: Tip,
}

impl IconButton {
    /// A button that looks as [`set`](Self::set) says, with its label on this side.
    pub(super) fn new(mtm: MainThreadMarker, side: Side, on_click: impl Fn() + 'static) -> Self {
        let button = ComputedButton::new(mtm, "", on_click);
        button.view.setImagePosition(NSCellImagePosition::ImageOnly);
        // With a border it would not take on a color.
        button.view.setBordered(false);
        let view: Retained<NSView> =
            Retained::into_super(Retained::into_super(button.view.clone()));
        let tip = Tip::new(mtm, &view, side, TIP_DELAY);
        Self { button, tip }
    }

    /// Changes the symbol, its color, what it is called, and the key that does the same.
    pub(super) fn set(&self, image: &str, label: &str, key: &'static str, color: &NSColor) {
        self.button.view.setImage(symbol(image, label).as_deref());
        name(&self.button.view, label);
        self.tip.set(label, key);
        self.tip.set_tint(color);
    }

    /// Takes the label away, as the button moves or goes.
    pub(super) fn end_tip(&self) {
        self.tip.end();
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSButton {
        &self.button.view
    }
}

/// Has a button offer to read a text aloud, or to stop.
pub(super) fn listen_button(button: &IconButton, reading: bool) {
    let (image, label) = if reading {
        ("stop.fill", "Stop")
    } else {
        ("speaker.wave.2", "Listen")
    };
    button.set(image, label, "", &NSColor::secondaryLabelColor());
}

/// A small label for what is less important.
pub(super) fn small_label(mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(ns_string!(""), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(
        NSFont::smallSystemFontSize(),
    )));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label
}

/// A rounded background, without a color yet.
pub(super) fn rounded(mtm: MainThreadMarker, radius: f64) -> Retained<NSBox> {
    let back = NSBox::new(mtm);
    back.setBoxType(NSBoxType::Custom);
    back.setTitlePosition(NSTitlePosition::NoTitle);
    back.setCornerRadius(radius);
    back
}

/// A white symbol on a small rounded tile of this color.
pub(super) fn symbol_tile(
    mtm: MainThreadMarker,
    image: &str,
    color: &NSColor,
    side: f64,
) -> Retained<NSView> {
    let icon = NSImageView::new(mtm);
    icon.setImage(symbol(image, "").as_deref());
    icon.setSymbolConfiguration(Some(
        &NSImageSymbolConfiguration::configurationWithPointSize_weight(side * 0.55, 0.0),
    ));
    tile(mtm, &icon, NSPoint::ZERO, color, side)
}

/// A white image on a small rounded tile of this color, this far right of and below its middle.
pub(super) fn tile(
    mtm: MainThreadMarker,
    icon: &NSImageView,
    off: NSPoint,
    color: &NSColor,
    side: f64,
) -> Retained<NSView> {
    let back = NSBox::new(mtm);
    back.setBoxType(NSBoxType::Custom);
    back.setTitlePosition(NSTitlePosition::NoTitle);
    // Keeps a dark tile apart from a dark window.
    back.setBorderWidth(0.5);
    back.setBorderColor(&NSColor::colorWithWhite_alpha(1.0, 0.25));
    back.setCornerRadius(side / 4.0);
    back.setFillColor(color);
    icon.setContentTintColor(Some(&NSColor::whiteColor()));
    let tile = NSView::new(mtm);
    for (view, off) in [(&*back as &NSView, NSPoint::ZERO), (icon, off)] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        tile.addSubview(view);
        view.centerXAnchor()
            .constraintEqualToAnchor_constant(&tile.centerXAnchor(), off.x)
            .setActive(true);
        view.centerYAnchor()
            .constraintEqualToAnchor_constant(&tile.centerYAnchor(), off.y)
            .setActive(true);
    }
    for view in [&*back as &NSView, &tile] {
        for length in [view.widthAnchor(), view.heightAnchor()] {
            length.constraintEqualToConstant(side).setActive(true);
        }
    }
    tile
}
