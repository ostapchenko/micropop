//! The row about a feature's shortcut.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSTextField};
use objc2_foundation::NSString;

use super::form::{entry, hint, label, minor_label, notice, row};
use crate::settings_model::{Action, ShortcutView};
use crate::ui::name;
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, Send};

/// The shortcut, and the button that records another.
pub(super) struct ShortcutRow {
    view: Retained<NSStackView>,
    shortcut: Retained<NSTextField>,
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
        let shortcut = minor_label(mtm);
        let button = ActionButton::push(mtm, send);
        let notice = notice(mtm);
        let view = row(
            mtm,
            &[
                &entry(mtm, &label(mtm, "Shortcut"), &[&shortcut, button.view()]),
                notice.view(),
                &hint(mtm, purpose),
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
        self.shortcut
            .setStringValue(&NSString::from_str(&shown.text));
        let (title, action, label) = if shown.recording {
            ("Cancel", Action::StopRecording, "Cancel recording")
        } else {
            ("Record", self.record.clone(), self.label)
        };
        self.button.set(Some((title, action)));
        name(self.button.view(), label);
        self.button.view().setEnabled(can_change);
        self.notice.set(shown.notice.as_ref());
    }
}
