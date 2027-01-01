//! The page about the providers that turn speech into text, and text into speech.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{Send, menu};
use super::key_row::{KeyActions, KeyRow};
use super::model_row::ModelRow;
use super::option_row::OptionRow;
use crate::settings_model::{Action, AudioAction, SettingsModel, VoiceAction, VoiceKey};
use crate::ui::components::card::{Card, entry, hint, page, row, section};
use crate::ui::components::label::Label;
use crate::ui::components::layout::column;
use crate::ui::components::picker::Picker;

const KEY_ACTIONS: KeyActions = KeyActions {
    edit: |empty| Action::Audio(AudioAction::EditKey { empty }),
    test: |key| Action::Audio(AudioAction::TestKey(key)),
    save: |key| Action::Audio(AudioAction::SaveKey(key)),
};

const VOICE_KEY_ACTIONS: KeyActions = KeyActions {
    edit: |empty| Action::Voice(VoiceAction::EditKey { empty }),
    test: |key| Action::Voice(VoiceAction::TestKey(key)),
    save: |key| Action::Voice(VoiceAction::SaveKey(key)),
};

/// The controls for the audio provider, its key, its model and its options, and for the voice provider.
pub(super) struct AudioPage {
    view: Retained<NSStackView>,
    provider: Picker<Action>,
    help: Label,
    key: KeyRow,
    model: ModelRow,
    /// Holds a row for each option of the chosen provider.
    options_view: Retained<NSStackView>,
    options: RefCell<Vec<OptionRow>>,
    voice: Picker<Action>,
    voice_help: Label,
    voice_key: KeyRow,
    /// Says where the key is set if it has no row here.
    shared_key: Label,
    /// The row to choose a voice for a language.
    speaker_row: Retained<NSStackView>,
    speaker_language: Picker<Action>,
    speaker: Picker<Action>,
    send: Send,
}

impl AudioPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let provider = menu(mtm, send, "Audio provider");
        let help = hint(mtm, "");
        let key = KeyRow::new(mtm, send, KEY_ACTIONS);
        let model = ModelRow::new(
            mtm,
            send,
            |id| Action::Audio(AudioAction::SetModel(id)),
            Action::Audio(AudioAction::ReloadModels),
        );
        let options_view = column(mtm, &[]);
        options_view.setSpacing(0.0);
        let provider_row = row(
            mtm,
            &[
                &entry(mtm, Label::new(mtm, "Provider").view(), &[provider.view()]),
                help.view(),
            ],
        );
        let card = Card::new(
            mtm,
            &[&provider_row, key.view(), model.view(), &options_view],
        );
        let voice = menu(mtm, send, "Voice provider");
        let voice_help = hint(mtm, "");
        let voice_key = KeyRow::new(mtm, send, VOICE_KEY_ACTIONS);
        let shared_key = hint(mtm, "Uses the key saved under Speech to Text.");
        let speaker_language = menu(mtm, send, "Language of the voice");
        let speaker = menu(mtm, send, "Voice");
        let speaker_row = row(
            mtm,
            &[
                &entry(
                    mtm,
                    Label::new(mtm, "Voice").view(),
                    &[speaker_language.view(), speaker.view()],
                ),
                hint(mtm, "Each language has a voice of its own.").view(),
            ],
        );
        let provider_row = row(
            mtm,
            &[
                &entry(mtm, Label::new(mtm, "Provider").view(), &[voice.view()]),
                voice_help.view(),
                shared_key.view(),
            ],
        );
        let voice_card = Card::new(mtm, &[&provider_row, voice_key.view(), &speaker_row]);
        let view = page(
            mtm,
            &[
                Label::title(mtm, "Audio").view(),
                &section(
                    mtm,
                    "Speech to Text",
                    card.view(),
                    "Turns what you say into text, wherever you use the microphone. Changes \
                     apply from the next recording.",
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
            help,
            key,
            model,
            options_view,
            options: RefCell::new(Vec::new()),
            voice,
            voice_help,
            voice_key,
            shared_key,
            speaker_row,
            speaker_language,
            speaker,
            send: Rc::clone(send),
        }
    }

    fn render_voice(&self, model: &SettingsModel) {
        let voices = model.voices();
        self.voice.offer(
            voices
                .iter()
                .map(|voice| {
                    (
                        voice.name.to_owned(),
                        Action::Voice(VoiceAction::Choose(voice.id)),
                    )
                })
                .collect(),
        );
        let chosen = model.voice();
        let id = chosen.map(|voice| voice.id);
        let place = voices.iter().position(|voice| Some(voice.id) == id);
        self.voice.select(place);
        self.voice.view().setEnabled(model.can_choose_voice());
        let help = chosen.map_or("", |voice| voice.help);
        self.voice_help.set_or_hide(help);

        let key = model.voice_key();
        let shared = key == VoiceKey::Shared;
        self.shared_key.view().setHidden(!shared);
        self.voice_key
            .view()
            .setHidden(!matches!(key, VoiceKey::Own(_)));
        if let VoiceKey::Own(key) = &key {
            self.voice_key.render(key);
        }

        let choices = model.voice_choices();
        self.speaker_row.setHidden(choices.is_none());
        let Some(choices) = choices else { return };
        let titled = |title: &str, action| (title.to_owned(), Action::Voice(action));
        let languages = choices.languages.iter();
        self.speaker_language.set(
            languages
                .map(|one| titled(one.name, VoiceAction::ShowLanguage(one.language)))
                .collect(),
            &Action::Voice(VoiceAction::ShowLanguage(choices.shown.language)),
        );
        let speakers = choices.shown.choices.iter();
        self.speaker.offer(
            speakers
                .map(|one| titled(one.label, VoiceAction::Pick(one.value)))
                .collect(),
        );
        let mut speakers = choices.shown.choices.iter();
        self.speaker
            .select(speakers.position(|one| Some(*one) == choices.chosen));
        self.speaker.view().setEnabled(model.can_change());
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
        let service = model.audio_service();
        self.help.set_or_hide(service.map_or("", |one| one.help));
        let needs_key = service.is_some_and(|one| one.needs_key);
        self.key.view().setHidden(!needs_key);
        let chosen = service.map(|one| one.id);
        let place = providers.iter().position(|one| Some(one.id) == chosen);
        self.provider.select(place);
        self.provider.view().setEnabled(model.can_choose_audio());
        self.key.render(&model.audio_key());
        let models = model.audio_models();
        self.model.view().setHidden(models.is_none());
        if let Some(models) = &models {
            self.model.render(models, model.can_change());
        }
        self.render_options(model);
        self.render_voice(model);
    }
}
