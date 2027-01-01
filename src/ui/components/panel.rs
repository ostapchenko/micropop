//! The floating window pop-ups live in.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSButton, NSColor, NSEvent, NSEventType,
    NSFloatingWindowLevel, NSImage, NSLayoutConstraint, NSPanel, NSScreen, NSScroller, NSTextView,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSEdgeInsets, NSObjectProtocol, NSPoint, NSRect, NSSize};

use crate::ui::keys::KeyPress;

const CORNER_RADIUS: f64 = 16.0;

/// How much of the screen's height is left free above a pop-up when it opens.
const SPACE_ABOVE: f64 = 0.2;

type KeyHandler = Box<dyn Fn(KeyPress) -> bool>;

struct PanelIvars {
    on_key: KeyHandler,
    /// Whether text that cannot be edited is there to be selected, rather than to drag by.
    for_reading: bool,
}

define_class!(
    // SAFETY: NSPanel's subclassing rules are kept (every override that replaces behaviour calls
    // super for what it does not handle), and KeyPanel does not implement Drop.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PanelIvars]
    struct KeyPanel;

    impl KeyPanel {
        // Borderless windows refuse the keyboard by default.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        // Keys are taken here, before any view sees them, so focus makes no difference.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::LeftMouseDown
                && self.is_handle(event.locationInWindow())
            {
                // A click there would also have given the pop-up the keyboard.
                self.makeKeyWindow();
                self.performWindowDragWithEvent(event);
            } else if !self.handles(event) {
                // SAFETY: the superclass implements this method with this signature.
                let () = unsafe { msg_send![super(self), sendEvent: event] };
            }
        }

        // Shortcuts are offered here first, and sent as events only if this returns false.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the superclass implements this method with this signature.
            self.handles(event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }

        // The last stop for a key that no view uses, such as a letter while listening. macOS
        // would beep.
        #[unsafe(method(noResponderFor:))]
        fn no_responder_for(&self, event: Sel) {
            if event != sel!(keyDown:) {
                // SAFETY: the superclass implements this method with this signature.
                let () = unsafe { msg_send![super(self), noResponderFor: event] };
            }
        }
    }
);

impl KeyPanel {
    fn new(mtm: MainThreadMarker, size: NSSize, ivars: PanelIvars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: this is NSPanel's designated initialiser with the argument types it takes.
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: NSRect::new(NSPoint::ZERO, size),
                // Has to be non-activating from the start to take keys in the background.
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::Buffered,
                defer: true,
            ]
        }
    }

    /// Whether the pop-up can be dragged at this point: everywhere but on what a click is for.
    fn is_handle(&self, point: NSPoint) -> bool {
        let mut view = self
            .contentView()
            .and_then(|content| content.hitTest(point));
        while let Some(current) = view {
            let takes_clicks = current.downcast_ref::<NSButton>().is_some()
                || current.downcast_ref::<NSScroller>().is_some()
                // Live text cannot be edited yet, and is most of the pop-up.
                || current
                    .downcast_ref::<NSTextView>()
                    .is_some_and(|text| text.isEditable() || self.ivars().for_reading);
            if takes_clicks {
                return false;
            }
            // SAFETY: the views belong to this window, which is alive.
            view = unsafe { current.superview() };
        }
        true
    }

    fn handles(&self, event: &NSEvent) -> bool {
        event.r#type() == NSEventType::KeyDown
            && (self.ivars().on_key)(KeyPress::from_event(self.mtm(), event))
    }
}

/// A borderless window that floats above every app and takes the keyboard without making
/// Micropop the active app.
pub(in crate::ui) struct Panel {
    window: Retained<KeyPanel>,
    content: Retained<NSView>,
}

impl Panel {
    /// A hidden panel around `content`, as large as its constraints ask.
    ///
    /// Every key press goes to `on_key` first, and no further if that returns true.
    #[must_use]
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        content: &NSView,
        on_key: impl Fn(KeyPress) -> bool + 'static,
    ) -> Self {
        let ivars = PanelIvars {
            on_key: Box::new(on_key),
            for_reading: false,
        };
        Self::with_ivars(mtm, content, ivars)
    }

    /// As [`new`](Self::new), but text that cannot be edited can be selected with the mouse,
    /// so the panel is not dragged by it.
    #[must_use]
    pub(in crate::ui) fn for_reading(
        mtm: MainThreadMarker,
        content: &NSView,
        on_key: impl Fn(KeyPress) -> bool + 'static,
    ) -> Self {
        let ivars = PanelIvars {
            on_key: Box::new(on_key),
            for_reading: true,
        };
        Self::with_ivars(mtm, content, ivars)
    }

    fn with_ivars(mtm: MainThreadMarker, content: &NSView, ivars: PanelIvars) -> Self {
        content.layoutSubtreeIfNeeded();
        let window = KeyPanel::new(mtm, content.fittingSize(), ivars);
        // SAFETY: closing must not release the window, which `Panel` owns.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setLevel(NSFloatingWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setHidesOnDeactivate(false);
        // "Hide Others" in another app must not take away a pop-up that is listening.
        window.setCanHide(false);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(true);
        window.setContentView(Some(&background(mtm, content)));

        let panel = Self {
            window,
            content: content.retain(),
        };
        panel.fit();
        panel
    }

    /// Opens the panel on the screen with the mouse pointer and gives it the keyboard.
    pub(in crate::ui) fn show(&self) {
        self.fit();
        self.place();
        self.focus();
    }

    fn place(&self) {
        let mouse = NSEvent::mouseLocation();
        let screen = NSScreen::screens(self.window.mtm())
            .iter()
            .find(|screen| is_on(mouse, screen.frame()))
            .or_else(|| NSScreen::mainScreen(self.window.mtm()));
        if let Some(screen) = screen {
            let frame = opening_frame(self.window.frame().size, screen.visibleFrame());
            self.window.setFrame_display(frame, true);
        }
    }

    /// Opens the panel again where it was closed, and gives it the keyboard.
    pub(in crate::ui) fn bring_back(&self) {
        self.fit();
        self.focus();
    }

    /// Whether the panel can be dragged at this point of its window.
    #[must_use]
    pub(in crate::ui) fn is_handle(&self, point: NSPoint) -> bool {
        self.window.is_handle(point)
    }

    /// Gives an open panel the keyboard again, where it is.
    pub(in crate::ui) fn focus(&self) {
        // The screen it was on may have been disconnected.
        let screens = NSScreen::screens(self.window.mtm());
        let frame = self.window.frame();
        if !screens.iter().any(|screen| overlap(frame, screen.frame())) {
            self.place();
        }
        // The usual ordering call is ignored while another app is active.
        self.window.orderFrontRegardless();
        self.window.makeKeyWindow();
    }

    /// Closes the panel. The keyboard returns to the active app by itself.
    pub(in crate::ui) fn hide(&self) {
        self.window.orderOut(None);
    }

    /// Makes the panel as high as its content, keeping the top edge where it is.
    pub(in crate::ui) fn fit(&self) {
        self.content.layoutSubtreeIfNeeded();
        let current = self.window.frame();
        let visible = self.window.screen().map(|screen| screen.visibleFrame());
        let frame = resized_frame(current, self.content.fittingSize().height.ceil(), visible);
        if frame != current {
            self.window.setFrame_display(frame, true);
            self.window.invalidateShadow();
        }
    }

    /// Whether the panel has the keyboard.
    #[must_use]
    pub(in crate::ui) fn has_keyboard(&self) -> bool {
        self.window.isKeyWindow()
    }

    /// The height of the screen the panel is on, without the menu bar and the Dock.
    pub(in crate::ui) fn screen_height(&self) -> f64 {
        self.window
            .screen()
            .or_else(|| NSScreen::mainScreen(self.window.mtm()))
            .map_or(f64::MAX, |screen| screen.visibleFrame().size.height)
    }

    /// Whether the cursor is in this view.
    pub(in crate::ui) fn is_focused(&self, view: &NSView) -> bool {
        self.window
            .firstResponder()
            .is_some_and(|focus| focus.isEqual(Some(view)))
    }

    /// Puts the cursor in this view.
    pub(in crate::ui) fn focus_view(&self, view: &NSView) {
        self.window.makeFirstResponder(Some(view));
    }
}

/// The system's pop-up material with rounded corners, and the content on it.
fn background(mtm: MainThreadMarker, content: &NSView) -> Retained<NSVisualEffectView> {
    let background = NSVisualEffectView::new(mtm);
    background.setMaterial(NSVisualEffectMaterial::Popover);
    background.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    // Micropop is never the active app, which would otherwise dim it.
    background.setState(NSVisualEffectState::Active);
    background.setMaskImage(Some(&rounded_mask(CORNER_RADIUS)));

    content.setTranslatesAutoresizingMaskIntoConstraints(false);
    background.addSubview(content);
    // The bottom is left free: `fit` sizes the window, and keeps its top edge in place.
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        content
            .topAnchor()
            .constraintEqualToAnchor(&background.topAnchor()),
        content
            .leadingAnchor()
            .constraintEqualToAnchor(&background.leadingAnchor()),
    ]));
    background
}

/// A rounded rectangle whose middle stretches to any size.
pub(in crate::ui) fn rounded_mask(radius: f64) -> Retained<NSImage> {
    let side = radius * 2.0 + 1.0;
    let draw = RcBlock::new(move |rect: NSRect| {
        NSColor::blackColor().setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
        Bool::YES
    });
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw);
    // Images stretch unless told otherwise, which macOS insists on here. Saying so would break it:
    // `objc2-app-kit` 0.3.2 has the values of `Stretch` and `Tile` swapped on Apple silicon.
    image.setCapInsets(NSEdgeInsets {
        top: radius,
        left: radius,
        bottom: radius,
        right: radius,
    });
    image
}

/// Whether the mouse is on this screen. The top row of pixels has the screen's highest y.
fn is_on(mouse: NSPoint, screen: NSRect) -> bool {
    let (min, max) = (screen.min(), screen.max());
    mouse.x >= min.x && mouse.x < max.x && mouse.y > min.y && mouse.y <= max.y
}

/// Whether any of the frame is on this screen.
fn overlap(frame: NSRect, screen: NSRect) -> bool {
    frame.min().x < screen.max().x
        && frame.max().x > screen.min().x
        && frame.min().y < screen.max().y
        && frame.max().y > screen.min().y
}

/// Where a pop-up of this size opens: centred, in the upper part of the visible screen.
fn opening_frame(size: NSSize, visible: NSRect) -> NSRect {
    let x = visible.min().x + (visible.size.width - size.width) / 2.0;
    let top = visible.max().y - visible.size.height * SPACE_ABOVE;
    let frame = NSRect::new(NSPoint::new(x.round(), (top - size.height).round()), size);
    raised_onto(frame, visible)
}

/// The frame with a new height and the same top edge, moved up only if growing would take it off
/// the screen. One the owner has dragged partly off stays there.
pub(in crate::ui) fn resized_frame(frame: NSRect, height: f64, visible: Option<NSRect>) -> NSRect {
    let resized = NSRect::new(
        NSPoint::new(frame.origin.x, frame.max().y - height),
        NSSize::new(frame.size.width, height),
    );
    match visible {
        Some(visible) if frame.min().y >= visible.min().y => raised_onto(resized, visible),
        Some(_) | None => resized,
    }
}

/// Moves a frame up if it reaches below the visible screen.
fn raised_onto(mut frame: NSRect, visible: NSRect) -> NSRect {
    frame.origin.y = frame.origin.y.max(visible.min().y);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    }

    #[test]
    fn the_mouse_is_on_one_of_two_adjacent_screens() {
        let left = rect(0.0, 0.0, 1000.0, 800.0);
        let right = rect(1000.0, 0.0, 1000.0, 800.0);
        for (x, y, on_left, on_right) in [
            (500.0, 400.0, true, false),
            (1000.0, 400.0, false, true),
            (500.0, 800.0, true, false),
            (500.0, 0.0, false, false),
            (500.0, 900.0, false, false),
        ] {
            let mouse = NSPoint::new(x, y);
            assert_eq!(is_on(mouse, left), on_left, "{x} {y}");
            assert_eq!(is_on(mouse, right), on_right, "{x} {y}");
        }
    }

    #[test]
    fn opens_centred_in_the_upper_part_of_its_screen() {
        let frame = opening_frame(
            NSSize::new(400.0, 100.0),
            rect(1000.0, 200.0, 1000.0, 800.0),
        );
        assert_eq!(frame, rect(1300.0, 740.0, 400.0, 100.0));
    }

    #[test]
    fn a_tall_popup_opens_fully_on_screen() {
        let frame = opening_frame(NSSize::new(400.0, 700.0), rect(0.0, 50.0, 1000.0, 800.0));
        assert_eq!(frame, rect(300.0, 50.0, 400.0, 700.0));
    }

    #[test]
    fn growing_keeps_the_top_edge() {
        let visible = Some(rect(0.0, 0.0, 1000.0, 800.0));
        let frame = resized_frame(rect(300.0, 500.0, 400.0, 100.0), 180.0, visible);
        assert_eq!(frame, rect(300.0, 420.0, 400.0, 180.0));
    }

    #[test]
    fn growing_past_the_bottom_of_the_screen_moves_the_popup_up() {
        let visible = Some(rect(0.0, 0.0, 1000.0, 800.0));
        let frame = resized_frame(rect(300.0, 50.0, 400.0, 100.0), 180.0, visible);
        assert_eq!(frame, rect(300.0, 0.0, 400.0, 180.0));
    }

    #[test]
    fn a_popup_dragged_partly_below_the_screen_stays_there() {
        let visible = Some(rect(0.0, 0.0, 1000.0, 800.0));
        let frame = resized_frame(rect(300.0, -40.0, 400.0, 100.0), 120.0, visible);
        assert_eq!(frame, rect(300.0, -60.0, 400.0, 120.0));
    }

    #[test]
    fn a_popup_is_on_a_screen_as_long_as_any_of_it_is() {
        let screen = rect(0.0, 0.0, 1000.0, 800.0);
        assert!(overlap(rect(990.0, -90.0, 400.0, 100.0), screen));
        assert!(!overlap(rect(1000.0, 0.0, 400.0, 100.0), screen));
        assert!(!overlap(rect(0.0, 800.0, 400.0, 100.0), screen));
    }

    #[test]
    fn growing_while_not_on_a_screen_keeps_the_top_edge() {
        let frame = resized_frame(rect(0.0, 0.0, 400.0, 100.0), 180.0, None);
        assert_eq!(frame, rect(0.0, -80.0, 400.0, 180.0));
    }
}
