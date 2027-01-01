//! The small label that says what something is for while the mouse is over it.

use std::cell::{Cell, RefCell};

use objc2::rc::{Retained, Weak};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBox, NSBoxType, NSButton, NSColor, NSEvent, NSFont, NSFontWeightMedium, NSTextField,
    NSTitlePosition, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize, NSString};

use super::motion::{after, fade_in};

/// Seconds after which a label goes again, as it can cover something.
const SHOWN: f64 = 3.0;
const PADDING: NSSize = NSSize::new(8.0, 4.0);
const RADIUS: f64 = 7.0;
/// The space between the two words, to what the label is about, and to the window's edge.
const GAP: f64 = 6.0;

/// Where a label goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    /// Centered above what it is about, or below if there is no room.
    Above,
    /// To the right of the whole line that it is in, so that it covers nothing.
    AfterLine,
}

struct Ivars {
    about: Weak<NSView>,
    side: Side,
    /// Seconds until the label appears.
    delay: f64,
    words: RefCell<Words>,
    /// The color of a symbol that brightens under the mouse.
    tint: RefCell<Option<Retained<NSColor>>>,
    inside: Cell<bool>,
    /// Counts the visits of the mouse, so that an earlier one can be told apart.
    visits: Cell<u64>,
    label: RefCell<Option<Retained<NSBox>>>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Words {
    text: String,
    /// The key that does the same; empty for none.
    key: &'static str,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Hover does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Hover;

    impl Hover {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.enter();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.leave();
        }
    }
);

impl Hover {
    fn new(
        mtm: MainThreadMarker,
        about: &Retained<NSView>,
        side: Side,
        delay: f64,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            about: Weak::from_retained(about),
            side,
            delay,
            words: RefCell::default(),
            tint: RefCell::new(None),
            inside: Cell::new(false),
            visits: Cell::new(0),
            label: RefCell::new(None),
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }

    fn enter(&self) {
        let ivars = self.ivars();
        ivars.inside.set(true);
        ivars.visits.set(ivars.visits.get() + 1);
        self.show_tint();
        self.later(ivars.delay, Self::show);
    }

    /// Does this after some seconds, if the mouse has not left meanwhile.
    fn later(&self, seconds: f64, act: fn(&Self)) {
        let visit = self.ivars().visits.get();
        let this = Weak::from(self);
        after(self.mtm(), seconds, move || {
            if let Some(this) = this.load()
                && this.ivars().inside.get()
                && this.ivars().visits.get() == visit
            {
                act(&this);
            }
        });
    }

    fn leave(&self) {
        self.ivars().inside.set(false);
        self.show_tint();
        self.remove();
    }

    fn remove(&self) {
        if let Some(label) = self.ivars().label.take() {
            label.removeFromSuperview();
        }
    }

    fn show(&self) {
        if self.place() {
            if let Some(label) = &*self.ivars().label.borrow() {
                fade_in(label);
            }
            self.later(SHOWN, Self::remove);
        }
    }

    /// Puts the label beside what it is about. Returns whether there is one.
    fn place(&self) -> bool {
        self.remove();
        let words = self.ivars().words.borrow().clone();
        let Some(about) = self.ivars().about.load() else {
            return false;
        };
        let Some(window) = about.window().and_then(|window| window.contentView()) else {
            return false;
        };
        if words.text.is_empty() || about.isHiddenOrHasHiddenAncestor() {
            return false;
        }
        let label = label(self.mtm(), &words);
        // What is visible can reach beyond the view, and the view beyond what is visible.
        let seen = common(about.bounds(), about.visibleRect());
        let mut target = about.convertRect_toView(seen, Some(&window));
        let side = self.ivars().side;
        if side == Side::AfterLine {
            target.size.width = line_end(&about, &window) - target.min().x;
        }
        label.setFrameOrigin(origin(
            side,
            target,
            label.frame().size,
            window.bounds().size,
        ));
        window.addSubview(&label);
        self.ivars().label.replace(Some(label));
        true
    }

    fn set(&self, words: Words) {
        if *self.ivars().words.borrow() == words {
            return;
        }
        self.ivars().words.replace(words);
        // Under the mouse, the words change at once.
        if self.ivars().label.borrow().is_some() {
            self.place();
        }
    }

    fn show_tint(&self) {
        let about = self.ivars().about.load();
        let button = about.and_then(|about| about.downcast::<NSButton>().ok());
        let tint = self.ivars().tint.borrow();
        if let (Some(button), Some(tint)) = (button, &*tint) {
            // Other colors mean something, and stay.
            let plain = **tint == *NSColor::secondaryLabelColor();
            if plain && self.ivars().inside.get() {
                button.setContentTintColor(Some(&NSColor::labelColor()));
            } else {
                button.setContentTintColor(Some(tint));
            }
        }
    }
}

/// What a view says about itself while the mouse is over it.
pub(super) struct Tip {
    about: Weak<NSView>,
    area: Retained<NSTrackingArea>,
    // The area holds it weakly.
    hover: Retained<Hover>,
}

impl Tip {
    /// One without words, which shows nothing, for a label that appears after this many seconds.
    pub(super) fn new(
        mtm: MainThreadMarker,
        about: &Retained<NSView>,
        side: Side,
        delay: f64,
    ) -> Self {
        let hover = Hover::new(mtm, about, side, delay);
        // Micropop is never the active app while a pop-up is open.
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner implements both methods that these options call, and `Tip` removes
        // the area before it lets go of the owner.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                options,
                Some(&hover),
                None,
            )
        };
        about.addTrackingArea(&area);
        Self {
            about: Weak::from_retained(about),
            area,
            hover,
        }
    }

    /// Changes the words, and the key that does the same.
    pub(super) fn set(&self, text: &str, key: &'static str) {
        self.hover.set(Words {
            text: text.into(),
            key,
        });
    }

    /// Changes the color of a symbol, which brightens under the mouse if it is a plain one.
    pub(super) fn set_tint(&self, color: &NSColor) {
        self.hover.ivars().tint.replace(Some(color.into()));
        self.hover.show_tint();
    }

    /// Takes the label away, as what it is about moves or goes.
    pub(super) fn end(&self) {
        self.hover.leave();
    }
}

impl Drop for Tip {
    fn drop(&mut self) {
        self.hover.remove();
        if let Some(about) = self.about.load() {
            about.removeTrackingArea(&self.area);
        }
    }
}

fn label(mtm: MainThreadMarker, words: &Words) -> Retained<NSBox> {
    let back = NSBox::new(mtm);
    back.setBoxType(NSBoxType::Custom);
    back.setTitlePosition(NSTitlePosition::NoTitle);
    back.setBorderWidth(0.0);
    back.setCornerRadius(RADIUS);
    back.setContentViewMargins(NSSize::ZERO);
    back.setFillColor(&NSColor::colorWithWhite_alpha(0.08, 0.94));
    let mut end = PADDING.width;
    let mut height: f64 = 0.0;
    for (text, strength) in [(words.text.as_str(), 1.0), (words.key, 0.55)] {
        if text.is_empty() {
            continue;
        }
        let part = NSTextField::labelWithString(&NSString::from_str(text), mtm);
        // SAFETY: the constant is a number that AppKit provides.
        let weight = unsafe { NSFontWeightMedium };
        part.setFont(Some(&NSFont::systemFontOfSize_weight(
            NSFont::smallSystemFontSize(),
            weight,
        )));
        part.setTextColor(Some(&NSColor::colorWithWhite_alpha(1.0, strength)));
        part.sizeToFit();
        part.setFrameOrigin(NSPoint::new(end, PADDING.height));
        end += part.frame().size.width + GAP;
        height = height.max(part.frame().size.height);
        back.addSubview(&part);
    }
    back.setFrameSize(NSSize::new(
        end - GAP + PADDING.width,
        height + 2.0 * PADDING.height,
    ));
    back
}

/// Where the last visible view in the same line ends.
fn line_end(view: &NSView, window: &NSView) -> f64 {
    // SAFETY: the view belongs to its window, which is alive.
    let line = unsafe { view.superview() };
    let others = line.map(|line| line.subviews().to_vec());
    others
        .unwrap_or_default()
        .iter()
        .filter(|other| !other.isHidden())
        .map(|other| {
            other
                .convertRect_toView(other.bounds(), Some(window))
                .max()
                .x
        })
        .fold(f64::MIN, f64::max)
}

/// The part that two rectangles share.
fn common(one: NSRect, other: NSRect) -> NSRect {
    let min = NSPoint::new(
        one.min().x.max(other.min().x),
        one.min().y.max(other.min().y),
    );
    let max = NSPoint::new(
        one.max().x.min(other.max().x),
        one.max().y.min(other.max().y),
    );
    let size = NSSize::new((max.x - min.x).max(0.0), (max.y - min.y).max(0.0));
    NSRect::new(min, size)
}

/// Where a label of this size goes, always inside the window.
fn origin(side: Side, target: NSRect, label: NSSize, window: NSSize) -> NSPoint {
    let above = target.max().y + GAP;
    let (x, y) = if side == Side::AfterLine {
        let middle = target.min().y + (target.size.height - label.height) / 2.0;
        (target.max().x + GAP, middle)
    } else {
        let x = target.min().x + (target.size.width - label.width) / 2.0;
        let below = (target.min().y - GAP - label.height).max(GAP);
        let has_room = above + label.height + GAP <= window.height;
        (x, if has_room { above } else { below })
    };
    let last = (window.width - label.width - GAP).max(GAP);
    NSPoint::new(x.clamp(GAP, last).round(), y.round())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: NSSize = NSSize::new(500.0, 300.0);
    const LABEL: NSSize = NSSize::new(80.0, 20.0);

    fn at(x: f64, y: f64) -> (f64, f64) {
        let target = NSRect::new(NSPoint::new(x, y), NSSize::new(20.0, 20.0));
        let place = origin(Side::Above, target, LABEL, WINDOW);
        (place.x, place.y)
    }

    #[test]
    fn a_label_is_centered_above_its_target() {
        assert_eq!(at(200.0, 100.0), (170.0, 126.0));
    }

    #[test]
    fn a_label_after_a_line_is_level_with_it() {
        let line = NSRect::new(NSPoint::new(16.0, 100.0), NSSize::new(50.0, 18.0));
        let place = origin(Side::AfterLine, line, LABEL, WINDOW);
        assert_eq!((place.x, place.y), (72.0, 99.0));
    }

    #[test]
    fn a_label_stays_inside_the_window() {
        assert_eq!(at(0.0, 100.0).0, GAP);
        assert_eq!(at(480.0, 100.0).0, 500.0 - 80.0 - GAP);
        assert_eq!(at(200.0, 270.0).1, 270.0 - GAP - 20.0, "below at the top");
    }
}
