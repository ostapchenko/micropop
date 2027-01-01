//! The row that shows a message.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSLayoutAttribute, NSLayoutConstraintOrientation, NSStackView, NSView};
use objc2_foundation::NSArray;

use super::button::{Button, Face};
use super::color::Ink;
use super::icon::Icon;
use super::label::Label;
use crate::notice::{Notice, NoticeAction};

/// What a notice shows. The symbols differ in shape, as they have no color.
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

/// A row with a symbol, the message and sometimes a button; hidden without a notice.
pub(in crate::ui) struct NoticeView {
    row: Retained<NSStackView>,
    icon: Icon,
    label: Label,
    button: Button,
    /// What a click on the button is for.
    action: Rc<Cell<Option<NoticeAction>>>,
    shown: RefCell<Option<Notice>>,
}

impl NoticeView {
    /// An empty row; clicks on its button go to `on_action`.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        on_action: impl Fn(NoticeAction) + 'static,
    ) -> Self {
        let icon = Icon::new(mtm, Ink::Strong);
        let action = Rc::<Cell<Option<NoticeAction>>>::default();
        let button = Button::new(mtm, {
            let action = Rc::clone(&action);
            move || {
                if let Some(action) = action.get() {
                    on_action(action);
                }
            }
        });
        // The message wraps; the symbol and button keep their size.
        let label = Label::wrapping(mtm, "").gives_way();
        label.view().setContentHuggingPriority_forOrientation(
            1.0,
            NSLayoutConstraintOrientation::Horizontal,
        );

        let views: [&NSView; 3] = [icon.view(), label.view(), button.view()];
        let row = NSStackView::stackViewWithViews(&NSArray::from_slice(&views), mtm);
        row.setAlignment(NSLayoutAttribute::FirstBaseline);
        row.setHidden(true);
        Self {
            row,
            icon,
            label,
            button,
            action,
            shown: RefCell::new(None),
        }
    }

    /// Shows this notice, or none.
    pub(in crate::ui) fn set(&self, notice: Option<&Notice>) {
        if self.shown.borrow().as_ref() == notice {
            return;
        }
        self.shown.replace(notice.cloned());
        self.row.setHidden(notice.is_none());
        let Some(notice) = notice else { return };

        let look = look(notice);
        self.icon.set(look.symbol, look.kind);
        self.label.set(look.text);
        self.button.view().setHidden(look.button.is_none());
        self.action.set(look.button.map(|(_, action)| action));
        if let Some((title, _)) = look.button {
            self.button.set(Face::new(title, "gearshape"));
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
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
