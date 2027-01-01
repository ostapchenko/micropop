//! The page about the providers that turn speech into text, and text into speech.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{Send, menu};
use super::key_row::{KeyActions, KeyRow};
use super::option_row::OptionRow;
use crate::settings_model::{Action, AudioAction, SettingsModel};
use crate::ui::components::card::{Card, entry, hint, page, row, section};
use crate::ui::components::label::Label;
use crate::ui::components::layout::column;
use crate::ui::components::picker::Picker;

const KEY_ACTIONS: KeyActions = KeyActions {
    edit: |empty| Action::Audio(AudioAction::EditKey { empty }),
    test: |key| Action::Audio(AudioAction::TestKey(key)),
    save: |key| Action::Audio(AudioAction::SaveKey(key)),
};

/// The controls for the audio provider, its key and its options, and for the voice provider.
pub(super) struct AudioPage {
    view: Retained<NSStackView>,
    provider: Picker<Action>,
    key: KeyRow,
    /// Holds a row for each option of the chosen provider.
    options_view: Retained<NSStackView>,
    options: RefCell<Vec<OptionRow>>,
    voice: Picker<Action>,
    voice_help: Label,
    send: Send,
}

impl AudioPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let provider = menu(mtm, send, "Audio provider");
        let key = KeyRow::new(mtm, send, KEY_ACTIONS);
        let options_view = column(mtm, &[]);
        options_view.setSpacing(0.0);
        let provider_row = row(
            mtm,
            &[&entry(
                mtm,
                Label::new(mtm, "Provider").view(),
                &[provider.view()],
            )],
        );
        let card = Card::new(mtm, &[&provider_row, key.view(), &options_view]);
        let voice = menu(mtm, send, "Voice provider");
        let voice_help = hint(mtm, "");
        let voice_card = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &entry(mtm, Label::new(mtm, "Provider").view(), &[voice.view()]),
                    voice_help.view(),
                ],
            )],
        );
        let view = page(
            mtm,
            &[
                Label::title(mtm, "Audio").view(),
                &section(
                    mtm,
                    "Speech to Text",
                    card.view(),
                    "Turns what you say into text, wherever you use the microphone. Changes \
                     apply from the next recording; the key is saved only when you click Save.",
                ),
                &section(
                    mtm,
                    "Read Aloud",
                    voice_card.view(),
                    "The voice behind every Listen button.",
                ),
            ],
        );
        Self {
            view,
            provider,
            key,
            options_view,
            options: RefCell::new(Vec::new()),
            voice,
            voice_help,
            send: Rc::clone(send),
        }
    }

    fn render_voice(&self, model: &SettingsModel) {
        let voices = model.voices();
        self.voice.offer(
            voices
                .iter()
                .map(|voice| (voice.name.to_owned(), Action::ChooseVoice(voice.id)))
                .collect(),
        );
        let chosen = model.voice();
        let id = chosen.map(|voice| voice.id);
        let place = voices.iter().position(|voice| Some(voice.id) == id);
        self.voice.select(place);
        self.voice.view().setEnabled(model.can_change());
        let help = chosen.map_or("", |voice| voice.help);
        self.voice_help.set_or_hide(help);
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
        self.provider.offer(
            providers
                .iter()
                .map(|one| {
                    (
                        one.name.to_owned(),
                        Action::Audio(AudioAction::Choose(one.id)),
                    )
                })
                .collect(),
        );
        let chosen = model.audio_service().map(|one| one.id);
        let place = providers.iter().position(|one| Some(one.id) == chosen);
        self.provider.select(place);
        self.provider.view().setEnabled(model.can_choose_audio());
        self.key.render(&model.audio_key());
        self.render_options(model);
        self.render_voice(model);
    }
}
