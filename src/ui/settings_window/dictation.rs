//! The page about dictating.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{Send, switch};
use super::shortcut_row::ShortcutRow;
use crate::settings_model::{Action, SettingsModel};
use crate::ui::components::card::{Card, hint, page, row, section};
use crate::ui::components::label::Label;
use crate::ui::components::switch::Switch;

/// The controls for the shortcut, and for what opening Micropop does.
pub(super) struct DictationPage {
    view: Retained<NSStackView>,
    shortcut: ShortcutRow,
    when_opened: Switch,
}

impl DictationPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let shortcut = ShortcutRow::new(
            mtm,
            send,
            Action::Record,
            "Record a new dictation shortcut",
            "Starts a dictation in any app. Press it again to finish and insert the text.",
        );
        let when_opened = switch(
            mtm,
            send,
            "Start when Micropop is opened",
            Action::DictateWhenOpened,
        );
        let card = Card::new(
            mtm,
            &[
                shortcut.view(),
                &row(
                    mtm,
                    &[
                        &when_opened.entry(mtm),
                        hint(
                            mtm,
                            "For when you open Micropop yourself. At login it only waits in the \
                             menu bar.",
                        )
                        .view(),
                    ],
                ),
            ],
        );
        let view = page(
            mtm,
            &[
                Label::title(mtm, "Dictation").view(),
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
            when_opened,
        }
    }
}

impl Page for DictationPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        self.shortcut.render(&model.shortcut(), model.can_change());
        self.when_opened
            .set(model.dictates_when_opened(), model.can_change());
    }
}
