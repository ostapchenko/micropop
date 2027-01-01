//! The page about dictating.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSTextField, NSView};
use objc2_foundation::NSString;

use super::Page;
use super::form::{Card, entry, hint, label, minor_label, notice, page, row, section, title};
use super::switch::Switch;
use crate::settings_model::{Action, SettingsModel};
use crate::ui::name;
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, Send};

/// The controls for the shortcut, and for what opening Micropop does.
pub(super) struct DictationPage {
    view: Retained<NSStackView>,
    shortcut: Retained<NSTextField>,
    record: ActionButton,
    shortcut_notice: NoticeView,
    when_opened: Switch,
}

impl DictationPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let shortcut = minor_label(mtm);
        let record = ActionButton::push(mtm, send);
        let shortcut_notice = notice(mtm);
        let when_opened = Switch::new(
            mtm,
            send,
            "Start when Micropop is opened",
            Action::DictateWhenOpened,
        );
        let card = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &entry(mtm, &label(mtm, "Shortcut"), &[&shortcut, record.view()]),
                        shortcut_notice.view(),
                        &hint(
                            mtm,
                            "Starts a dictation in any app. Press it again to finish and insert \
                             the text.",
                        ),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &when_opened.entry(mtm),
                        &hint(
                            mtm,
                            "For when you open Micropop yourself. At login it only waits in the \
                             menu bar.",
                        ),
                    ],
                ),
            ],
        );
        let view = page(
            mtm,
            &[
                &title(mtm, "Dictation"),
                &section(
                    mtm,
                    "",
                    card.view(),
                    "Speak instead of typing, in any app. Your languages are in Audio.",
                ),
            ],
        );
        Self {
            view,
            shortcut,
            record,
            shortcut_notice,
            when_opened,
        }
    }

    fn render_shortcut(&self, model: &SettingsModel) {
        let shortcut = model.shortcut();
        self.shortcut
            .setStringValue(&NSString::from_str(&shortcut.text));
        let (title, action, label) = if shortcut.recording {
            ("Cancel", Action::StopRecording, "Cancel recording")
        } else {
            ("Record", Action::Record, "Record a new dictation shortcut")
        };
        self.record.set(Some((title, action)));
        name(self.record.view(), label);
        self.record.view().setEnabled(model.can_change());
        self.shortcut_notice.set(shortcut.notice.as_ref());
    }
}

impl Page for DictationPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        self.render_shortcut(model);
        self.when_opened
            .set(model.dictates_when_opened(), model.can_change());
    }
}
