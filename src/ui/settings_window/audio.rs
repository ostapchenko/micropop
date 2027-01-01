//! The page about the provider that turns speech into text.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::form::{Card, entry, label, page, row, section, title};
use super::key_row::{KeyActions, KeyRow};
use super::option_row::OptionRow;
use crate::settings_model::{Action, AudioAction, SettingsModel};
use crate::ui::settings_controls::{PopUp, Send};
use crate::ui::{column, name};

const KEY_ACTIONS: KeyActions = KeyActions {
    edit: |empty| Action::Audio(AudioAction::EditKey { empty }),
    test: |key| Action::Audio(AudioAction::TestKey(key)),
    save: |key| Action::Audio(AudioAction::SaveKey(key)),
};

/// The controls for the audio provider, its key and its options.
pub(super) struct AudioPage {
    view: Retained<NSStackView>,
    provider: PopUp,
    key: KeyRow,
    /// Holds a row for each option of the chosen provider.
    options_view: Retained<NSStackView>,
    options: RefCell<Vec<OptionRow>>,
    send: Send,
}

impl AudioPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let provider = PopUp::choice(mtm, send);
        name(provider.view(), "Audio provider");
        let key = KeyRow::new(mtm, send, KEY_ACTIONS);
        let options_view = column(mtm, &[]);
        options_view.setSpacing(0.0);
        let provider_row = row(
            mtm,
            &[&entry(mtm, &label(mtm, "Provider"), &[provider.view()])],
        );
        let card = Card::new(mtm, &[&provider_row, key.view(), &options_view]);
        let view = page(
            mtm,
            &[
                &title(mtm, "Audio"),
                &section(
                    mtm,
                    "",
                    card.view(),
                    "Turns what you say into text, wherever you use the microphone. Changes \
                     apply from the next recording; the key is saved only when you click Save.",
                ),
            ],
        );
        Self {
            view,
            provider,
            key,
            options_view,
            options: RefCell::new(Vec::new()),
            send: Rc::clone(send),
        }
    }

    fn render_options(&self, model: &SettingsModel) {
        let views = model.options();
        let mut rows = self.options.borrow_mut();
        // Rows are rebuilt only for another service, so that a click keeps the focus.
        let same = rows.len() == views.len()
            && rows
                .iter()
                .zip(&views)
                .all(|(row, view)| std::ptr::eq(row.spec, view.spec));
        if !same {
            for row in rows.drain(..) {
                row.view.removeFromSuperview();
            }
            for view in &views {
                let row = OptionRow::new(self.view.mtm(), view.spec, &self.send);
                self.options_view.addArrangedSubview(&row.view);
                rows.push(row);
            }
        }
        for (row, view) in rows.iter().zip(&views) {
            row.render(view, model.can_change());
        }
    }
}

impl Page for AudioPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let providers = model.audio_services();
        self.provider.set(
            providers
                .iter()
                .map(|one| (one.name, Action::Audio(AudioAction::Choose(one.id))))
                .collect(),
        );
        let chosen = model.audio_service().map(|one| one.id);
        let place = providers.iter().position(|one| Some(one.id) == chosen);
        self.provider.select(place);
        self.provider.view().setEnabled(model.can_choose_audio());
        self.key.render(&model.audio_key());
        self.render_options(model);
    }
}
