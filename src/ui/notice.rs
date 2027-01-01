//! The row that shows a message.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSButton, NSColor, NSImageView, NSLayoutAttribute, NSLayoutConstraintOrientation, NSStackView,
    NSTextField, NSView,
};
use objc2_foundation::{NSArray, NSObject, NSString, ns_string};

use super::symbol;
use crate::notice::{Notice, NoticeAction};

/// What a notice shows. The symbols differ in shape, so color is never the only sign.
#[derive(Debug, PartialEq, Eq)]
struct Look<'a> {
    symbol: &'static str,
    kind: &'static str,
    text: &'a str,
    button: Option<(&'static str, NoticeAction)>,
}

fn look(notice: &Notice) -> Look<'_> {
    let (symbol, kind, text, action) = match notice {
        Notice::Error { text, action } => ("exclamationmark.octagon.fill", "Error", text, *action),
        Notice::Warning(text) => ("exclamationmark.triangle.fill", "Warning", text, None),
        Notice::Info(text) => ("info.circle.fill", "Information", text, None),
    };
    Look {
        symbol,
        kind,
        text,
        button: action.map(|action| (title(action), action)),
    }
}

fn title(action: NoticeAction) -> &'static str {
    match action {
        NoticeAction::OpenAudioSettings | NoticeAction::OpenTextSettings => "Open Settings",
        NoticeAction::OpenMicrophoneSettings => "Open Microphone Settings",
        NoticeAction::OpenAccessibilitySettings => "Open Accessibility Settings",
    }
}

fn color(notice: &Notice) -> Retained<NSColor> {
    match notice {
        Notice::Error { .. } => NSColor::systemRedColor(),
        Notice::Warning(_) => NSColor::systemOrangeColor(),
        Notice::Info(_) => NSColor::systemBlueColor(),
    }
}

struct TargetIvars {
    action: Cell<Option<NoticeAction>>,
    on_action: Box<dyn Fn(NoticeAction)>,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and ActionTarget does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TargetIvars]
    struct ActionTarget;

    impl ActionTarget {
        #[unsafe(method(act:))]
        fn act(&self, _sender: &NSButton) {
            if let Some(action) = self.ivars().action.get() {
                (self.ivars().on_action)(action);
            }
        }
    }
);

impl ActionTarget {
    fn new(mtm: MainThreadMarker, on_action: Box<dyn Fn(NoticeAction)>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars {
            action: Cell::new(None),
            on_action,
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

/// A row with a symbol, the message and sometimes a button; hidden without a notice.
pub(super) struct NoticeView {
    row: Retained<NSStackView>,
    icon: Retained<NSImageView>,
    label: Retained<NSTextField>,
    button: Retained<NSButton>,
    // The button holds its target weakly.
    target: Retained<ActionTarget>,
    shown: RefCell<Option<Notice>>,
}

impl NoticeView {
    /// An empty row; clicks on its button go to `on_action`.
    pub(super) fn new(mtm: MainThreadMarker, on_action: impl Fn(NoticeAction) + 'static) -> Self {
        let icon = NSImageView::new(mtm);
        let label = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        let target = ActionTarget::new(mtm, Box::new(on_action));
        // SAFETY: the target implements `act:` with a sender, and `NoticeView` keeps it alive.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                ns_string!(""),
                Some(&target),
                Some(sel!(act:)),
                mtm,
            )
        };
        // The message gives way and wraps; the symbol and button keep their size.
        label.setContentCompressionResistancePriority_forOrientation(
            250.0,
            NSLayoutConstraintOrientation::Horizontal,
        );
        label.setContentHuggingPriority_forOrientation(
            1.0,
            NSLayoutConstraintOrientation::Horizontal,
        );

        let views: [&NSView; 3] = [&icon, &label, &button];
        let row = NSStackView::stackViewWithViews(&NSArray::from_slice(&views), mtm);
        row.setAlignment(NSLayoutAttribute::FirstBaseline);
        row.setHidden(true);
        Self {
            row,
            icon,
            label,
            button,
            target,
            shown: RefCell::new(None),
        }
    }

    /// Shows this notice, or none.
    pub(super) fn set(&self, notice: Option<&Notice>) {
        if self.shown.borrow().as_ref() == notice {
            return;
        }
        self.shown.replace(notice.cloned());
        self.row.setHidden(notice.is_none());
        let Some(notice) = notice else { return };

        let look = look(notice);
        self.icon
            .setImage(symbol(look.symbol, look.kind).as_deref());
        self.icon.setContentTintColor(Some(&color(notice)));
        self.label.setStringValue(&NSString::from_str(look.text));
        self.button.setHidden(look.button.is_none());
        self.target
            .ivars()
            .action
            .set(look.button.map(|(_, action)| action));
        if let Some((title, _)) = look.button {
            self.button.setTitle(&NSString::from_str(title));
        }
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSView {
        &self.row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_offers_its_action() {
        for (action, title) in [
            (NoticeAction::OpenAudioSettings, "Open Settings"),
            (
                NoticeAction::OpenMicrophoneSettings,
                "Open Microphone Settings",
            ),
            (
                NoticeAction::OpenAccessibilitySettings,
                "Open Accessibility Settings",
            ),
        ] {
            let notice = Notice::Error {
                text: "No key".into(),
                action: Some(action),
            };
            assert_eq!(look(&notice).text, "No key");
            assert_eq!(look(&notice).button, Some((title, action)));
        }
    }

    #[test]
    fn notices_without_an_action_have_no_button() {
        for notice in [
            Notice::Error {
                text: "Text".into(),
                action: None,
            },
            Notice::Warning("Text".into()),
            Notice::Info("Text".into()),
        ] {
            assert_eq!(look(&notice).text, "Text");
            assert_eq!(look(&notice).button, None);
        }
    }

    #[test]
    fn each_kind_of_notice_has_its_own_symbol_and_name() {
        let error = Notice::Error {
            text: String::new(),
            action: None,
        };
        let looks = [
            error,
            Notice::Warning(String::new()),
            Notice::Info(String::new()),
        ]
        .map(|notice| (look(&notice).symbol, look(&notice).kind));
        assert_eq!(
            looks.map(|(_, kind)| kind),
            ["Error", "Warning", "Information"]
        );
        assert_ne!(looks[0].0, looks[1].0);
        assert_ne!(looks[1].0, looks[2].0);
        assert_ne!(looks[0].0, looks[2].0);
    }
}
