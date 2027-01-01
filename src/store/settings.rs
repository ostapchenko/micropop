//! Loading and saving what the owner chose: each setting as a key and a text, and the prompts.

use std::collections::BTreeMap;

use diesel::prelude::*;

use super::models::{PromptRow, Setting};
use super::schema::{prompts, settings};
use super::{Store, StoreError};
use crate::microphones::Device;
use crate::prompts::Prompt;
use crate::settings::{OwnModel, Settings, Theme, Tone, Translating};

/// What the key of a shortcut starts with; its name follows.
const SHORTCUT: &str = "shortcut.";
/// What the key of a provider's option starts with, as in `option.audio.deepgram.languages`.
const OPTION: &str = "option.";
/// Between the values of a setting that has several.
const COMMA: &str = ",";

impl Store {
    /// Returns the saved settings. What was never saved or cannot be understood has its default.
    ///
    /// # Errors
    /// If the database cannot be read.
    pub fn load_settings(&mut self) -> Result<Settings, StoreError> {
        let rows: Vec<Setting> = settings::table
            .select(Setting::as_select())
            .load(&mut self.conn)?;
        if rows.is_empty() {
            return Ok(Settings::default());
        }
        let prompts: Vec<PromptRow> = prompts::table
            .order(prompts::position)
            .select(PromptRow::as_select())
            .load(&mut self.conn)?;
        let saved = Saved(rows.into_iter().map(|row| (row.key, row.value)).collect());
        Ok(Settings {
            prompts: prompts.into_iter().map(read_prompt).collect(),
            ..saved.read()
        })
    }

    /// Replaces the saved settings.
    ///
    /// # Errors
    /// If the database cannot be written.
    pub fn save_settings(&mut self, chosen: &Settings) -> Result<(), StoreError> {
        let rows: Vec<_> = written(chosen)
            .into_iter()
            .map(|(key, value)| Setting { key, value })
            .collect();
        let prompts: Vec<_> = (0..).zip(&chosen.prompts).map(prompt_row).collect();
        self.conn.transaction(|conn| {
            diesel::delete(settings::table).execute(conn)?;
            diesel::insert_into(settings::table)
                .values(rows)
                .execute(conn)?;
            diesel::delete(prompts::table).execute(conn)?;
            diesel::insert_into(prompts::table)
                .values(prompts)
                .execute(conn)?;
            Ok(())
        })
    }
}

fn prompt_row((position, prompt): (i64, &Prompt)) -> PromptRow {
    PromptRow {
        id: prompt.id.clone(),
        position,
        name: prompt.name.clone(),
        instructions: prompt.instructions.clone(),
        shortcut: prompt.shortcut.clone(),
    }
}

fn read_prompt(row: PromptRow) -> Prompt {
    Prompt {
        id: row.id,
        name: row.name,
        instructions: row.instructions,
        shortcut: row.shortcut,
    }
}

/// Every setting as it is saved. An empty text means that there is none.
fn written(chosen: &Settings) -> BTreeMap<String, String> {
    // Without `..`, so that a new setting cannot be forgotten here.
    let Settings {
        shortcuts,
        audio,
        options,
        microphone,
        text,
        voice,
        prompts: _,
        prompts_model,
        prompts_take_selection,
        translation,
        dictate_when_opened,
        theme,
        sounds,
        keep_days,
    } = chosen;
    let Translating {
        shortcut,
        languages,
        from,
        to,
        while_typing,
        tone,
        model,
        takes_selection,
    } = translation;
    let or_none = |value: &Option<String>| value.clone().unwrap_or_default();
    let device = |part: fn(&Device) -> &String| microphone.as_ref().map(part).cloned();
    let provider = |own: &Option<OwnModel>| own.as_ref().map(|own| own.provider.clone());
    let own_model = |own: &Option<OwnModel>| own.as_ref().and_then(|own| own.model.clone());
    let mut all = BTreeMap::from(
        [
            ("audio.provider", audio.clone()),
            ("text.provider", text.clone()),
            ("voice.provider", voice.clone()),
            ("microphone.id", or_none(&device(|one| &one.id))),
            ("microphone.name", or_none(&device(|one| &one.name))),
            ("prompts.provider", or_none(&provider(prompts_model))),
            ("prompts.model", or_none(&own_model(prompts_model))),
            ("prompts.take_selection", prompts_take_selection.to_string()),
            ("translation.shortcut", or_none(shortcut)),
            ("translation.languages", languages.join(COMMA)),
            ("translation.from", or_none(from)),
            ("translation.to", or_none(to)),
            ("translation.while_typing", while_typing.to_string()),
            ("translation.tone", tone.name().into()),
            ("translation.provider", or_none(&provider(model))),
            ("translation.model", or_none(&own_model(model))),
            ("translation.take_selection", takes_selection.to_string()),
            ("dictation.when_opened", dictate_when_opened.to_string()),
            ("theme", theme.name().into()),
            ("sounds", sounds.to_string()),
            (
                "history.keep_days",
                keep_days.map_or_default(|days| days.to_string()),
            ),
        ]
        .map(|(key, value)| (key.to_owned(), value)),
    );
    for (name, keys) in shortcuts {
        all.insert(format!("{SHORTCUT}{name}"), keys.clone());
    }
    for (account, options) in options {
        for (option, values) in options {
            all.insert(format!("{OPTION}{account}.{option}"), values.join(COMMA));
        }
    }
    all
}

/// The settings as they were saved.
struct Saved(BTreeMap<String, String>);

impl Saved {
    /// The settings, apart from the prompts.
    fn read(&self) -> Settings {
        let first = Settings::default();
        let translation = first.translation;
        let id = self.text("microphone.id", None);
        let name = self.text("microphone.name", None);
        let mut shortcuts = first.shortcuts;
        shortcuts.extend(self.starting(SHORTCUT));
        let mut options = BTreeMap::<_, BTreeMap<_, _>>::new();
        for (key, values) in self.starting(OPTION) {
            if let Some((account, option)) = key.rsplit_once('.') {
                let options = options.entry(account.to_owned()).or_default();
                options.insert(option.to_owned(), several(&values));
            }
        }
        Settings {
            shortcuts,
            audio: self.chosen("audio.provider", first.audio),
            options,
            microphone: id.zip(name).map(|(id, name)| Device { id, name }),
            text: self.chosen("text.provider", first.text),
            voice: self.chosen("voice.provider", first.voice),
            prompts: first.prompts,
            prompts_model: self.own_model("prompts"),
            prompts_take_selection: self
                .parsed("prompts.take_selection", first.prompts_take_selection),
            translation: Translating {
                shortcut: self.text("translation.shortcut", translation.shortcut),
                languages: self
                    .text("translation.languages", None)
                    .map_or(translation.languages, |codes| several(&codes)),
                from: self.text("translation.from", translation.from),
                to: self.text("translation.to", translation.to),
                while_typing: self.parsed("translation.while_typing", translation.while_typing),
                tone: self
                    .0
                    .get("translation.tone")
                    .and_then(|name| Tone::named(name))
                    .unwrap_or(translation.tone),
                model: self.own_model("translation"),
                takes_selection: self
                    .parsed("translation.take_selection", translation.takes_selection),
            },
            dictate_when_opened: self.parsed("dictation.when_opened", first.dictate_when_opened),
            theme: self
                .0
                .get("theme")
                .and_then(|name| Theme::named(name))
                .unwrap_or(first.theme),
            sounds: self.parsed("sounds", first.sounds),
            keep_days: self
                .0
                .get("history.keep_days")
                .and_then(|days| days.parse().ok()),
        }
    }

    /// The text saved under this key; an empty one means none, and a missing one the default.
    fn text(&self, key: &str, default: Option<String>) -> Option<String> {
        match self.0.get(key) {
            Some(text) => Some(text.clone()).filter(|text| !text.is_empty()),
            None => default,
        }
    }

    fn chosen(&self, key: &str, default: String) -> String {
        self.text(key, None).unwrap_or(default)
    }

    fn parsed(&self, key: &str, default: bool) -> bool {
        let saved = self.0.get(key).and_then(|text| text.parse().ok());
        saved.unwrap_or(default)
    }

    fn own_model(&self, feature: &str) -> Option<OwnModel> {
        Some(OwnModel {
            provider: self.text(&format!("{feature}.provider"), None)?,
            model: self.text(&format!("{feature}.model"), None),
        })
    }

    /// What is saved under keys that start with this, by the rest of the key.
    fn starting(&self, start: &str) -> impl Iterator<Item = (String, String)> {
        self.0.iter().filter_map(move |(key, value)| {
            Some((key.strip_prefix(start)?.to_owned(), value.clone()))
        })
    }
}

fn several(values: &str) -> Vec<String> {
    let values = values.split(COMMA).filter(|value| !value.is_empty());
    values.map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::open;
    use super::*;

    /// Settings in which nothing has its default.
    fn changed() -> Settings {
        let own_model = |model: Option<&str>| {
            Some(OwnModel {
                provider: "ollama".into(),
                model: model.map(Into::into),
            })
        };
        let options = BTreeMap::from([
            ("languages".into(), vec!["en".into(), "uk".into()]),
            ("none".into(), Vec::new()),
        ]);
        Settings {
            shortcuts: BTreeMap::from([("dictation".into(), "ctrl+KeyD".into())]),
            audio: "other".into(),
            options: BTreeMap::from([("audio.deepgram".into(), options)]),
            microphone: Some(Device {
                id: "usb-1".into(),
                name: "Headset, left".into(),
            }),
            text: "openai".into(),
            voice: "deepgram".into(),
            prompts: vec![Prompt {
                id: "own-0".into(),
                name: "Mine".into(),
                instructions: "Do it,\nplease.".into(),
                shortcut: None,
            }],
            prompts_model: own_model(Some("small")),
            prompts_take_selection: false,
            translation: Translating {
                shortcut: None,
                languages: vec!["de".into(), "pl".into()],
                from: Some("de".into()),
                to: None,
                while_typing: false,
                tone: Tone::Formal,
                model: own_model(None),
                takes_selection: false,
            },
            dictate_when_opened: false,
            theme: Theme::Dark,
            sounds: true,
            keep_days: Some(30),
        }
    }

    #[test]
    fn settings_come_back_as_they_were_saved_last() {
        let (_dir, path, mut store) = open();
        assert_eq!(store.load_settings().unwrap(), Settings::default());
        for settings in [changed(), Settings::default(), changed()] {
            store.save_settings(&settings).unwrap();
            let mut reopened = Store::open(&path).unwrap();
            assert_eq!(reopened.load_settings().unwrap(), settings);
        }
    }

    #[test]
    fn deleted_prompts_stay_deleted() {
        let (_dir, _path, mut store) = open();
        let none = Settings {
            prompts: Vec::new(),
            ..Settings::default()
        };
        store.save_settings(&none).unwrap();
        assert_eq!(store.load_settings().unwrap(), none);
    }

    #[test]
    fn only_a_setting_that_is_missing_or_cannot_be_understood_gets_its_default() {
        let (_dir, _path, mut store) = open();
        store.save_settings(&changed()).unwrap();
        diesel::update(settings::table.find("theme"))
            .set(settings::value.eq("purple"))
            .execute(&mut store.conn)
            .unwrap();
        diesel::delete(settings::table.find("sounds"))
            .execute(&mut store.conn)
            .unwrap();
        let first = Settings::default();
        let expected = Settings {
            theme: first.theme,
            sounds: first.sounds,
            ..changed()
        };
        assert_eq!(store.load_settings().unwrap(), expected);
    }
}
