//! The choices for translations in Settings.

use super::{Effect, SettingsModel, ShortcutView};
use crate::config::behavior::{FEWEST_LANGUAGES, MOST_LANGUAGES};
use crate::languages::{LANGUAGES, known};
use crate::services::Choice;
use crate::settings::Tone;
use crate::shortcuts::TRANSLATION;

/// The tones and what they are called.
pub const TONES: &[(Tone, &str)] = &[
    (Tone::Automatic, "Automatic"),
    (Tone::Formal, "Formal"),
    (Tone::Informal, "Informal"),
];

/// What the owner did on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationAction {
    /// Record a shortcut.
    Record,
    /// Offer the language with this code too.
    Add(&'static str),
    /// No longer offer it.
    Remove(&'static str),
    /// Move a language to another place in the list.
    Move {
        /// The language's code.
        language: &'static str,
        /// The place it goes to.
        to: usize,
    },
    /// Translate while typing, or only on Enter.
    WhileTyping(bool),
    /// Address the reader in this tone.
    SetTone(Tone),
    /// Start with the selected text, or empty.
    TakeSelection(bool),
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationView {
    /// The shortcut's row.
    pub shortcut: ShortcutView,
    /// The languages offered, in the owner's order.
    pub languages: Vec<Choice>,
    /// The ones that can be added.
    pub more: Vec<Choice>,
    /// Whether one can be removed.
    pub can_remove: bool,
    /// Whether the text is translated while it is typed.
    pub while_typing: bool,
    /// The place in [`TONES`] of the chosen one.
    pub tone: Option<usize>,
    /// Whether a translation starts with the selected text.
    pub takes_selection: bool,
}

impl SettingsModel {
    /// The Translation page, apart from its model.
    #[must_use]
    pub fn translation(&self) -> TranslationView {
        let chosen = &self.settings.translation;
        let languages: Vec<Choice> = chosen
            .languages
            .iter()
            .filter_map(|code| known(code))
            .collect();
        let more = if languages.len() < MOST_LANGUAGES {
            let all = LANGUAGES.iter().copied();
            all.filter(|one| !languages.contains(one)).collect()
        } else {
            Vec::new()
        };
        TranslationView {
            shortcut: self.shortcut_view(TRANSLATION),
            can_remove: languages.len() > FEWEST_LANGUAGES,
            languages,
            more,
            while_typing: chosen.while_typing,
            tone: TONES.iter().position(|(tone, _)| *tone == chosen.tone),
            takes_selection: chosen.takes_selection,
        }
    }

    pub(super) fn act_on_translation(&mut self, action: TranslationAction) -> Vec<Effect> {
        match action {
            TranslationAction::Record => self.record(TRANSLATION.into()),
            TranslationAction::Add(code) => self.change(|settings| {
                let languages = &mut settings.translation.languages;
                let has_room = languages.len() < MOST_LANGUAGES;
                if has_room && !languages.iter().any(|known| known == code) {
                    languages.push(code.into());
                }
            }),
            TranslationAction::Remove(code) => self.change(|settings| {
                let languages = &mut settings.translation.languages;
                if languages.len() > FEWEST_LANGUAGES {
                    languages.retain(|known| known != code);
                }
            }),
            TranslationAction::Move { language, to } => self.change(|settings| {
                let languages = &mut settings.translation.languages;
                let from = languages.iter().position(|known| known == language);
                if let Some(from) = from.filter(|_| to < languages.len()) {
                    let moved = languages.remove(from);
                    languages.insert(to, moved);
                }
            }),
            TranslationAction::WhileTyping(on) => {
                self.change(|settings| settings.translation.while_typing = on)
            }
            TranslationAction::SetTone(tone) => {
                self.change(|settings| settings.translation.tone = tone)
            }
            TranslationAction::TakeSelection(on) => {
                self.change(|settings| settings.translation.takes_selection = on)
            }
        }
    }

    /// Keeps the languages last translated between for the next time. They are used even while
    /// the stored settings are unreadable, but then they are not stored.
    pub fn remember_languages(&mut self, from: Option<String>, to: String) -> Vec<Effect> {
        let choose = |settings: &mut crate::settings::Settings| {
            settings.translation.from = from;
            settings.translation.to = Some(to);
        };
        if self.can_change() {
            self.change(choose)
        } else {
            choose(&mut self.settings);
            Vec::new()
        }
    }

    /// Whether a prompt starts with the selected text.
    #[must_use]
    pub fn prompts_take_selection(&self) -> bool {
        self.settings.prompts_take_selection
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{opened, unreadable};
    use super::super::{Action, Answer};
    use super::*;
    use crate::shortcuts;

    fn act(model: &mut SettingsModel, action: TranslationAction) -> Vec<Effect> {
        model.act(Action::Translation(action))
    }

    fn codes(model: &SettingsModel) -> Vec<&'static str> {
        let view = model.translation();
        view.languages.iter().map(|one| one.value).collect()
    }

    #[test]
    fn up_to_ten_languages_are_kept_in_the_order_they_were_added() {
        let mut model = opened(true);
        for code in ["pl", "de", "fr", "de", "it", "pt", "cs", "nl", "sv", "da"] {
            act(&mut model, TranslationAction::Add(code));
        }
        let all = ["en", "es", "pl", "de", "fr", "it", "pt", "cs", "nl", "sv"];
        assert_eq!(codes(&model), all);
        assert_eq!(model.translation().more, []);
    }

    #[test]
    fn two_languages_always_stay() {
        let mut model = opened(true);
        assert!(!model.translation().can_remove);
        assert_eq!(act(&mut model, TranslationAction::Remove("en")), []);
        act(&mut model, TranslationAction::Add("de"));
        act(&mut model, TranslationAction::Remove("en"));
        assert_eq!(codes(&model), ["es", "de"]);
    }

    #[test]
    fn languages_move_within_the_list() {
        let mut model = opened(true);
        act(&mut model, TranslationAction::Add("de"));
        let go = |language, to| TranslationAction::Move { language, to };
        act(&mut model, go("de", 0));
        assert_eq!(codes(&model), ["de", "en", "es"]);
        act(&mut model, go("de", 1));
        assert_eq!(codes(&model), ["en", "de", "es"]);
        for nowhere in [go("de", 1), go("de", 3), go("fr", 0)] {
            assert_eq!(act(&mut model, nowhere), []);
        }
    }

    #[test]
    fn the_shortcut_is_recorded_like_any_other() {
        let mut model = opened(true);
        assert_eq!(model.translation().shortcut.text, "⌃⇧T");
        act(&mut model, TranslationAction::Record);
        assert!(model.translation().shortcut.recording);
        let key = shortcuts::parse("ctrl+alt+KeyT").unwrap();
        model.answer(Answer::ShortcutSet(TRANSLATION.into(), key, Ok(())));
        let saved = &model.current().unwrap().translation.shortcut;
        let saved = shortcuts::parse(saved.as_ref().unwrap());
        assert_eq!(saved, Ok(key));
    }

    #[test]
    fn the_last_languages_are_kept_even_while_nothing_can_be_stored() {
        let mut model = opened(true);
        let effects = model.remember_languages(Some("es".into()), "en".into());
        assert!(matches!(&*effects, [Effect::Store(_)]));
        let mut model = unreadable();
        assert_eq!(model.remember_languages(None, "es".into()), []);
        let (_, to) = model.current().unwrap().translation.last_languages();
        assert_eq!(to, "es");
    }

    #[test]
    fn the_switches_and_the_tone_are_stored() {
        let mut model = opened(true);
        for action in [
            TranslationAction::WhileTyping(false),
            TranslationAction::SetTone(Tone::Formal),
            TranslationAction::TakeSelection(false),
        ] {
            assert_eq!(act(&mut model, action).len(), 1);
        }
        let view = model.translation();
        assert!(!view.while_typing && !view.takes_selection);
        assert_eq!(view.tone, Some(1));
    }
}
