//! Buttons, with words or only a symbol.

use std::cell::Cell;
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSButton, NSCellImagePosition, NSColor, NSEvent, NSEventType,
    NSForegroundColorAttributeName, NSView,
};
use objc2_foundation::{
    NSAttributedString, NSMutableAttributedString, NSRange, NSString, ns_string,
};

use super::color::Ink;
use super::icon::{of_ink, of_size, symbol};
use super::layout::{set_height, set_width};
use super::name;
use super::target::Target;
use super::tip::{Side, Tip};

/// How a button with words looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct Face<'a> {
    title: &'a str,
    /// The symbol beside the title.
    icon: &'static str,
    danger: bool,
}

impl<'a> Face<'a> {
    /// A title with a symbol.
    pub(in crate::ui) const fn new(title: &'a str, icon: &'static str) -> Self {
        Self {
            title,
            icon,
            danger: false,
        }
    }

    /// The same for a button that deletes something.
    pub(in crate::ui) const fn danger(title: &'a str, icon: &'static str) -> Self {
        Self {
            title,
            icon,
            danger: true,
        }
    }
}

/// A button with words.
pub(in crate::ui) struct Button {
    view: Retained<NSButton>,
    /// Whether a click deletes something.
    danger: Rc<Cell<bool>>,
    _target: Retained<Target>,
}

impl Button {
    /// An ordinary button, which looks as [`set`](Self::set) says.
    pub(in crate::ui) fn new(mtm: MainThreadMarker, on_click: impl Fn() + 'static) -> Self {
        // SAFETY: there is no target or action yet, so nothing is required of them.
        let view =
            unsafe { NSButton::buttonWithTitle_target_action(ns_string!(""), None, None, mtm) };
        view.setImagePosition(NSCellImagePosition::ImageLeading);
        let danger = Rc::new(Cell::new(false));
        let target = Target::of(mtm, &view, {
            let danger = Rc::clone(&danger);
            move || {
                let event = NSApplication::sharedApplication(mtm).currentEvent();
                // By the second click, the button can be about something else, or be the answer
                // to what the first one asked.
                if !(danger.get() && event.is_some_and(|event| is_repeat(&event))) {
                    on_click();
                }
            }
        });
        Self {
            view,
            danger,
            _target: target,
        }
    }

    /// The same with this look from the start.
    pub(in crate::ui) fn with(self, face: Face<'_>) -> Self {
        self.set(face);
        self
    }

    /// The same with its symbol after the title.
    pub(in crate::ui) fn icon_last(self) -> Self {
        self.view
            .setImagePosition(NSCellImagePosition::ImageTrailing);
        self
    }

    /// Makes it look like the button that Return presses. A real one would take Return itself.
    pub(in crate::ui) fn prominent(self) -> Self {
        self.view
            .setBezelColor(Some(&NSColor::controlAccentColor()));
        self
    }

    /// Changes the title and the symbol.
    pub(in crate::ui) fn set(&self, face: Face<'_>) {
        self.view.setTitle(&NSString::from_str(face.title));
        // The title says the same as the symbol.
        let icon = symbol(face.icon, "");
        self.danger.set(face.danger);
        self.view.setHasDestructiveAction(face.danger);
        // A button with a border takes no tint, so its parts get the color themselves.
        let icon = if face.danger {
            self.view
                .setAttributedTitle(&in_ink(&self.view.attributedTitle(), Ink::Danger));
            icon.and_then(|icon| icon.imageWithSymbolConfiguration(&of_ink(Ink::Danger)))
        } else {
            icon
        };
        if icon.is_some() {
            self.view.setImage(icon.as_deref());
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSButton {
        &self.view
    }
}

/// Whether an event repeats the one before it, as in a double click or while a key is held.
fn is_repeat(event: &NSEvent) -> bool {
    match event.r#type() {
        NSEventType::KeyDown => event.isARepeat(),
        NSEventType::LeftMouseDown | NSEventType::LeftMouseUp => event.clickCount() > 1,
        _ => false,
    }
}

/// The same text in this color.
fn in_ink(text: &NSAttributedString, ink: Ink) -> Retained<NSAttributedString> {
    let colored = NSMutableAttributedString::from_attributed_nsstring(text);
    let whole = NSRange::new(0, text.length());
    // SAFETY: the attribute gets a color, which it takes, and the range is the whole text.
    unsafe {
        colored.addAttribute_value_range(NSForegroundColorAttributeName, &ink.color(), whole);
    }
    Retained::into_super(colored)
}

/// Seconds until a symbol says what it is for.
const TIP_DELAY: f64 = 0.35;

/// A button that is only a symbol, and says what it is for under the mouse.
pub(in crate::ui) struct IconButton {
    button: Button,
    tip: Tip,
}

impl IconButton {
    /// A button that looks as [`set`](Self::set) says, with its label on this side.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        side: Side,
        on_click: impl Fn() + 'static,
    ) -> Self {
        let button = Button::new(mtm, on_click);
        button.view.setImagePosition(NSCellImagePosition::ImageOnly);
        // With a border it would not take on a color.
        button.view.setBordered(false);
        let view: Retained<NSView> =
            Retained::into_super(Retained::into_super(button.view.clone()));
        let tip = Tip::new(mtm, &view, side, TIP_DELAY);
        Self { button, tip }
    }

    /// The same with a border, for a place beside buttons with words.
    pub(in crate::ui) fn bordered(self) -> Self {
        self.view().setBordered(true);
        self
    }

    /// The same in this size, with a symbol as large as text of `points`.
    pub(in crate::ui) fn sized(self, width: f64, height: f64, points: f64) -> Self {
        set_width(self.view(), width);
        set_height(self.view(), height);
        self.view().setSymbolConfiguration(Some(&of_size(points)));
        self
    }

    /// Changes the symbol, what it is called, the key that does the same, and its color.
    pub(in crate::ui) fn set(&self, image: &str, label: &str, key: &'static str, ink: Ink) {
        self.view().setImage(symbol(image, label).as_deref());
        name(self.view(), label);
        self.tip.set(label, key);
        self.tip.set_ink(ink);
    }

    /// Takes the label away, as the button moves or goes.
    pub(in crate::ui) fn end_tip(&self) {
        self.tip.end();
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSButton {
        &self.button.view
    }
}

/// Has a button offer to read a text aloud, or to stop.
pub(in crate::ui) fn listen_button(button: &IconButton, reading: bool) {
    let (image, label) = if reading {
        ("stop.fill", "Stop")
    } else {
        ("speaker.wave.2", "Listen")
    };
    button.set(image, label, "", Ink::Plain);
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSPoint;

    use super::*;

    fn click(count: isize) -> Retained<NSEvent> {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseUp,
            NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            count,
            1.0,
        )
        .unwrap()
    }

    fn space(repeat: bool) -> Retained<NSEvent> {
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            ns_string!(" "),
            ns_string!(" "),
            repeat,
            49,
        )
        .unwrap()
    }

    #[test]
    fn a_double_click_and_a_held_key_are_repeats() {
        assert!(!is_repeat(&click(1)));
        assert!(is_repeat(&click(2)));
        assert!(!is_repeat(&space(false)));
        assert!(is_repeat(&space(true)));
    }
}
