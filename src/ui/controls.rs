//! What controls are built on: a closure that runs when one is used.

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSButton, NSControl};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSObject, NSString,
};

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
