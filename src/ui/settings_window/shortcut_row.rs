//! The row about a feature's shortcut.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSStackView;

use super::controls::{ActionButton, Send};
use crate::settings_model::{Action, ShortcutView};
use crate::ui::components::button::Face;
use crate::ui::components::card::{entry, hint, notice, row};
use crate::ui::components::label::Label;
use crate::ui::components::name;
use crate::ui::components::notice::NoticeView;

/// How the button looks that records a shortcut, and while it does.
pub(super) const RECORD: Face<'_> = Face::new("Record", "record.circle");
pub(super) const CANCEL: Face<'_> = Face::new("Cancel", "xmark");

/// The shortcut, and the button that records another.
pub(super) struct ShortcutRow {
    view: Retained<NSStackView>,
    shortcut: Label,
    button: ActionButton,
    notice: NoticeView,
    record: Action,
    /// What `VoiceOver` calls the button.
    label: &'static str,
}

impl ShortcutRow {
    pub(super) fn new(
        mtm: MainThreadMarker,
        send: &Send,
        record: Action,
        name: &'static str,
        purpose: &str,
    ) -> Self {
        let shortcut = Label::minor(mtm);
        let button = ActionButton::push(mtm, send);
        let notice = notice(mtm);
        let view = row(
            mtm,
            &[
                &entry(
                    mtm,
                    Label::new(mtm, "Shortcut").view(),
                    &[shortcut.view(), button.view()],
                ),
                notice.view(),
                hint(mtm, purpose).view(),
            ],
        );
        Self {
            view,
            shortcut,
            button,
            notice,
            record,
            label: name,
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, shown: &ShortcutView, can_change: bool) {
        self.shortcut.set(&shown.text);
        let (face, action, label) = if shown.recording {
            (CANCEL, Action::StopRecording, "Cancel recording")
        } else {
            (RECORD, self.record.clone(), self.label)
        };
        self.button.set(Some((face, action)));
        name(self.button.view(), label);
        self.button.view().setEnabled(can_change);
        self.notice.set(shown.notice.as_ref());
    }
}
