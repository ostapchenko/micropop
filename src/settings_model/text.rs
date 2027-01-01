//! The text provider in Settings: its key and its models.

use super::key::{Key, KeyView, Test, TestFailure};
use super::{Effect, SettingsModel, Storage, problem, sentence};
use crate::notice::Notice;
use crate::secrets::{ApiKey, SecretError};
use crate::settings::text_account;
use crate::text::TextService;

/// What Settings needs to know about a text provider.
#[derive(Debug, Clone, Copy)]
pub struct TextInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// Whether it needs an API key.
    pub needs_key: bool,
    /// The model used until another is chosen.
    pub default_model: Option<&'static str>,
    /// An explanation; empty if none is needed.
    pub help: &'static str,
}

impl TextInfo {
    /// The default model as it is shown where none is chosen.
    pub(super) fn default_label(&self) -> Option<String> {
        self.default_model.map(|model| format!("{model} (default)"))
    }
}

impl From<&dyn TextService> for TextInfo {
    fn from(service: &dyn TextService) -> Self {
        Self {
            id: service.id(),
            name: service.name(),
            needs_key: service.needs_key(),
            default_model: service.default_model(),
            help: service.help(),
        }
    }
}

/// What the owner did with the text provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextAction {
    /// Use the service with this ID.
    Choose(&'static str),
    /// The key field was changed.
    EditKey {
        /// Whether nothing is left in it.
        empty: bool,
    },
    /// Try the key in the field, or the saved one if the field is untouched.
    TestKey(ApiKey),
    /// Save the key in the field.
    SaveKey(ApiKey),
    /// Use the model of this ID, or the default one if it is empty.
    SetModel(String),
    /// Ask the service for its models again.
    ReloadModels,
}

/// What the rows about the text provider show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextView {
    /// The key's row; `None` if the service needs none.
    pub key: Option<KeyView>,
    /// The chosen model; empty for the default one.
    pub model: String,
    /// Shown while none is chosen.
    pub placeholder: String,
    /// How far the list of models is.
    pub list: ModelList,
    /// What is expected of the owner, or going on.
    pub hint: String,
    /// What is wrong, or still missing.
    pub notice: Option<Notice>,
    /// An explanation; empty if none is needed.
    pub help: &'static str,
}

/// How far the list of models is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelList {
    /// It cannot be loaded without a key.
    NeedsKey,
    /// It is on its way.
    Loading,
    /// There are models to pick from.
    Ready(Vec<String>),
    /// There are none to pick from, but a name can be typed.
    Unavailable,
}

#[derive(Debug, Default)]
enum Models {
    #[default]
    Unknown,
    Loading,
    Loaded(Vec<String>),
    Failed(String),
}

/// Everything about the text provider but which one is chosen.
#[derive(Debug, Default)]
pub(super) struct Text {
    pub(super) services: Vec<TextInfo>,
    pub(super) key: Key,
    models: Models,
}

impl Text {
    /// Forgets everything about the service, for another one or another window.
    pub(super) fn start_afresh(&mut self) {
        self.key.start_afresh();
        self.models = Models::Unknown;
    }

    /// Finds out about the service what is not in the settings.
    pub(super) fn look_up(&mut self, service: &TextInfo) -> Vec<Effect> {
        if service.needs_key {
            vec![Effect::FindKey {
                account: text_account(service.id),
            }]
        } else {
            self.load_models(service)
        }
    }

    fn load_models(&mut self, service: &TextInfo) -> Vec<Effect> {
        self.models = Models::Loading;
        vec![Effect::LoadModels {
            service: service.id,
        }]
    }

    /// Loads the models once more, unless that is going on or needs a key first.
    pub(super) fn reload_models(&mut self, service: &TextInfo) -> Vec<Effect> {
        let possible = !service.needs_key || self.key.is_present();
        if possible && !matches!(self.models, Models::Loading) {
            self.load_models(service)
        } else {
            Vec::new()
        }
    }

    pub(super) fn key_found(
        &mut self,
        service: &TextInfo,
        found: Result<bool, SecretError>,
    ) -> Vec<Effect> {
        let has_key = found == Ok(true);
        self.key.found(found);
        if has_key {
            self.load_models(service)
        } else {
            Vec::new()
        }
    }

    /// The effects, and what went wrong.
    pub(super) fn key_saved(
        &mut self,
        service: &TextInfo,
        result: Result<(), SecretError>,
        open: bool,
    ) -> (Vec<Effect>, Option<String>) {
        let trouble = self.key.saved(result);
        let effects = if trouble.is_none() && open && self.key.is_present() {
            self.load_models(service)
        } else {
            self.models = Models::Unknown;
            Vec::new()
        };
        (effects, trouble)
    }

    pub(super) fn models_loaded(&mut self, result: Result<Vec<String>, TestFailure>) {
        self.models = match result {
            Ok(models) => Models::Loaded(models),
            Err(TestFailure::NoKey) => Models::Unknown,
            Err(TestFailure::Keychain(error)) => Models::Failed(sentence(&error)),
            Err(TestFailure::Service(failure)) => Models::Failed(failure.message),
        };
    }

    pub(super) fn tested(&mut self, test: Test, result: Result<(), TestFailure>, name: &str) {
        self.key.tested(test, result, name);
    }

    /// The rows. Without a model, `fallback` says which one is used.
    pub(super) fn view(
        &self,
        service: &TextInfo,
        model: &str,
        fallback: Option<String>,
        usable: bool,
    ) -> TextView {
        let name = service.name;
        let (list, hint, notice) = match &self.models {
            Models::Unknown if self.key.is_looking() => (
                ModelList::NeedsKey,
                "Waiting for the Keychain…".into(),
                None,
            ),
            Models::Unknown => (
                ModelList::NeedsKey,
                format!("Save your {name} key above, and the models you can use appear here."),
                None,
            ),
            Models::Loading => (
                ModelList::Loading,
                format!("Loading the list of models from {name}…"),
                None,
            ),
            Models::Loaded(models) if models.is_empty() => (
                ModelList::Unavailable,
                "Install a model, then try again.".into(),
                Some(Notice::Warning(format!("{name} has no models yet."))),
            ),
            Models::Loaded(models) => {
                let count = match models.len() {
                    1 => "1 model".to_owned(),
                    count => format!("{count} models"),
                };
                let missing = model.is_empty() && fallback.is_none();
                (
                    ModelList::Ready(models.clone()),
                    format!("{count} to pick from. Type to search."),
                    missing
                        .then(|| Notice::Warning(format!("Choose a model to start using {name}."))),
                )
            }
            Models::Failed(reason) => (
                ModelList::Unavailable,
                "Try again, or type the name of a model.".into(),
                Some(problem(format!(
                    "The list of models could not be loaded. {reason}"
                ))),
            ),
        };
        TextView {
            key: service.needs_key.then(|| self.key.view(usable)),
            model: model.into(),
            placeholder: fallback.unwrap_or_else(|| "Choose a model".into()),
            list,
            hint,
            notice,
            help: service.help,
        }
    }
}

impl SettingsModel {
    /// The text providers to choose from.
    #[must_use]
    pub fn text_services(&self) -> &[TextInfo] {
        &self.text.services
    }

    /// The chosen text provider; `None` if the saved one does not exist.
    #[must_use]
    pub fn text_service(&self) -> Option<&TextInfo> {
        self.text
            .services
            .iter()
            .find(|service| service.id == self.settings.text)
    }

    /// Whether another text provider can be chosen now.
    #[must_use]
    pub fn can_choose_text(&self) -> bool {
        self.can_change() && !self.text.key.is_saving()
    }

    /// The rows about the chosen text provider.
    #[must_use]
    pub fn text(&self) -> Option<TextView> {
        let service = self.text_service()?;
        let model = self.settings.text_model(service.id).unwrap_or_default();
        let usable = self.storage != Storage::Loading;
        let fallback = service.default_label();
        Some(self.text.view(service, model, fallback, usable))
    }

    pub(super) fn act_on_text(&mut self, action: TextAction) -> Vec<Effect> {
        if let TextAction::Choose(id) = action {
            if !self.can_choose_text() {
                return Vec::new();
            }
            let mut effects = self.change(|settings| settings.text = id.into());
            if !effects.is_empty() {
                self.text.start_afresh();
                if let Some(service) = self.text_service().copied() {
                    effects.extend(self.text.look_up(&service));
                }
            }
            return effects;
        }
        let Some(service) = self
            .text_service()
            .filter(|_| self.storage != Storage::Loading)
            .copied()
        else {
            return Vec::new();
        };
        match action {
            // Done above.
            TextAction::Choose(_) => Vec::new(),
            TextAction::EditKey { empty } => {
                self.text.key.edit(empty);
                Vec::new()
            }
            TextAction::TestKey(typed) => self
                .text
                .key
                .test(typed)
                .map(|(test, key)| Effect::TestTextKey {
                    test,
                    service: service.id,
                    key,
                })
                .into_iter()
                .collect(),
            TextAction::SaveKey(key) => {
                if self.text.key.save(&key) {
                    let account = text_account(service.id);
                    vec![Effect::SaveKey { account, key }]
                } else {
                    Vec::new()
                }
            }
            TextAction::ReloadModels => self.text.reload_models(&service),
            TextAction::SetModel(model) => {
                self.change(|settings| settings.set_text_model(service.id, model.trim()))
            }
        }
    }
}

/// The models that contain every word typed, in any order and case.
#[must_use]
pub fn matching<'a>(models: &'a [String], typed: &str) -> Vec<&'a String> {
    let typed = typed.to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    let fits = |model: &&String| {
        let model = model.to_lowercase();
        words.iter().all(|word| model.contains(word))
    };
    models.iter().filter(fits).collect()
}

/// The place among the matches of the one to offer first: the one with exactly this name, or else
/// the first. None while nothing is typed.
#[must_use]
pub fn best(matches: &[&String], typed: &str) -> Option<usize> {
    let typed = typed.trim();
    if typed.is_empty() || matches.is_empty() {
        return None;
    }
    let whole = |model: &&String| model.eq_ignore_ascii_case(typed);
    Some(matches.iter().position(whole).unwrap_or(0))
}

/// What is said while the owner searches the models and this many of them match.
#[must_use]
pub fn search_hint(matches: usize, models: usize) -> String {
    match matches {
        0 => "No model matches. Press Return to use this name anyway.".into(),
        1 => format!("1 of {models} models matches."),
        some => format!("{some} of {models} models match."),
    }
}

/// The model a search ends with if none was picked: the one with exactly this name, or the name
/// as it is if no model matches. Part of a name leaves it at `current`.
#[must_use]
pub fn found(models: &[String], typed: &str, current: &str) -> String {
    let typed = typed.trim();
    let whole = models
        .iter()
        .find(|model| model.eq_ignore_ascii_case(typed));
    if let Some(model) = whole {
        model.clone()
    } else if typed.is_empty() || matching(models, typed).is_empty() {
        typed.into()
    } else {
        current.into()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_search_finds_every_word_in_any_order_and_case() {
        let models = ["claude-opus-5-6", "claude-sonnet-5-6", "gpt-5.6"].map(String::from);
        let search = |typed| matching(&models, typed);
        assert_eq!(search("SON"), ["claude-sonnet-5-6"]);
        assert_eq!(
            search("5-6 claude"),
            ["claude-opus-5-6", "claude-sonnet-5-6"]
        );
        assert_eq!(search(" "), models.iter().collect::<Vec<_>>());
        assert_eq!(search("llama"), Vec::<&String>::new());
    }

    #[test]
    fn half_a_name_is_never_taken_for_a_model() {
        let models = ["claude-opus-5-6", "claude-sonnet-5-6"].map(String::from);
        let end = |typed| found(&models, typed, "before");
        assert_eq!(end("son"), "before");
        assert_eq!(end("Claude-Opus-5-6 "), "claude-opus-5-6");
        assert_eq!(end("brand-new"), "brand-new");
        assert_eq!(end(" "), "", "the default one");
        assert_eq!(found(&[], "typed", "before"), "typed");
    }

    #[test]
    fn the_exact_name_is_offered_before_longer_ones() {
        let models = ["gpt-5-mini", "gpt-5"].map(String::from);
        let place = |typed| best(&matching(&models, typed), typed);
        assert_eq!(place("gpt"), Some(0));
        assert_eq!(place("GPT-5"), Some(1));
        assert_eq!(place(""), None);
        assert_eq!(place("x"), None);
    }

    use super::super::tests::{find, said, unopened};
    use super::super::{Action, Answer, SettingsModel};
    use super::*;
    use crate::services::{Failure, FailureKind};
    use crate::settings::Settings;

    fn opened() -> (SettingsModel, Vec<Effect>) {
        let services = [("claude", true, Some("best")), ("ollama", false, None)].map(
            |(id, needs_key, default_model)| TextInfo {
                id,
                name: id,
                needs_key,
                default_model,
                help: "",
            },
        );
        let mut model = unopened().with_text(services.to_vec());
        model.loaded(Ok(Settings::default()));
        let effects = model.open();
        (model, effects)
    }

    fn act(model: &mut SettingsModel, action: TextAction) -> Vec<Effect> {
        model.act(Action::Text(action))
    }

    fn load(service: &'static str) -> Effect {
        Effect::LoadModels { service }
    }

    #[test]
    fn models_are_looked_up_once_a_key_is_known() {
        let (mut model, effects) = opened();
        let account = "text.claude".to_owned();
        assert!(effects.contains(&Effect::FindKey {
            account: account.clone()
        }));
        assert!(!effects.contains(&load("claude")));

        let found = Ok(true);
        let effects = model.answer(Answer::KeyFound { account, found });

        assert_eq!(effects, [load("claude")]);
        model.answer(Answer::ModelsLoaded {
            service: "claude",
            result: Ok(vec!["a".into(), "b".into()]),
        });
        let text = model.text().unwrap();
        assert_eq!(text.list, ModelList::Ready(vec!["a".into(), "b".into()]));
        assert!(text.hint.contains("2 models"), "{}", text.hint);
        assert_eq!(text.placeholder, "best (default)");
        assert_eq!(text.notice, None);
    }

    #[test]
    fn the_keys_of_both_services_are_kept_apart() {
        let (mut model, _) = opened();
        find(&mut model, "audio.deepgram", Ok(true));
        find(&mut model, "text.claude", Ok(false));
        assert_eq!(model.audio_key().placeholder, "Saved");
        let chat_key = |model: &SettingsModel| model.text().unwrap().key.unwrap();
        assert_eq!(chat_key(&model).placeholder, "Paste a key");

        act(&mut model, TextAction::EditKey { empty: false });
        assert!(!model.audio_key().can_save);
        let key = ApiKey::new("new");
        let account = "text.claude".to_owned();
        assert_eq!(
            act(&mut model, TextAction::SaveKey(key.clone())),
            [Effect::SaveKey {
                account: account.clone(),
                key
            }]
        );
        assert!(!model.can_choose_text());
        assert!(model.can_choose_audio());

        let result = Ok(());
        let effects = model.answer(Answer::KeySaved { account, result });

        assert_eq!(effects, [load("claude")]);
        assert_eq!(chat_key(&model).placeholder, "Saved");
        assert_eq!(model.audio_key().notice, None);
    }

    #[test]
    fn a_service_without_keys_has_no_key_row_and_lists_its_models_at_once() {
        let (mut model, _) = opened();
        let effects = act(&mut model, TextAction::Choose("ollama"));
        assert!(matches!(&effects[..], [Effect::Store(settings), last]
            if settings.text == "ollama" && *last == load("ollama")));
        let text = model.text().unwrap();
        assert_eq!(text.key, None);
        assert_eq!(text.placeholder, "Choose a model");
    }

    #[test]
    fn models_of_a_service_no_longer_chosen_are_ignored() {
        let (mut model, _) = opened();
        act(&mut model, TextAction::Choose("ollama"));
        model.answer(Answer::ModelsLoaded {
            service: "claude",
            result: Ok(vec!["a".into()]),
        });
        assert_eq!(model.text().unwrap().list, ModelList::Loading);
    }

    #[test]
    fn a_failed_look_up_is_explained_and_a_model_can_still_be_typed() {
        let (mut model, _) = opened();
        let failure = Failure {
            kind: FailureKind::Connection,
            message: "No connection.".into(),
        };
        model.answer(Answer::ModelsLoaded {
            service: "claude",
            result: Err(TestFailure::Service(failure)),
        });
        let text = model.text().unwrap();
        assert!(said(text.notice).contains("No connection."));
        assert_eq!(text.list, ModelList::Unavailable);
        act(&mut model, TextAction::SetModel(" typed ".into()));
        assert_eq!(model.text().unwrap().model, "typed");
    }

    #[test]
    fn a_key_saved_after_closing_warns_only_if_it_failed() {
        let (mut model, _) = opened();
        find(&mut model, "text.claude", Ok(false));
        act(&mut model, TextAction::EditKey { empty: false });
        act(&mut model, TextAction::SaveKey(ApiKey::new("new")));
        model.act(Action::Close);
        let effects = model.answer(Answer::KeySaved {
            account: "text.claude".into(),
            result: Err(SecretError::NoAccess("locked".into())),
        });
        assert!(matches!(&effects[..], [Effect::Warn(_)]));
    }

    #[test]
    fn the_model_row_says_what_it_waits_for() {
        let (mut model, _) = opened();
        let row = |model: &SettingsModel| {
            let text = model.text().unwrap();
            (text.list, text.hint)
        };
        assert!(row(&model).1.contains("Keychain"));
        find(&mut model, "text.claude", Ok(false));
        let (list, hint) = row(&model);
        assert_eq!(list, ModelList::NeedsKey);
        assert!(hint.contains("Save your claude key"), "{hint}");
        assert_eq!(act(&mut model, TextAction::ReloadModels), []);

        find(&mut model, "text.claude", Ok(true));
        let (list, hint) = row(&model);
        assert_eq!(list, ModelList::Loading);
        assert!(hint.contains("from claude"), "{hint}");
        assert_eq!(
            act(&mut model, TextAction::ReloadModels),
            [],
            "already on its way"
        );
    }

    #[test]
    fn a_list_that_failed_can_be_loaded_again() {
        let (mut model, _) = opened();
        find(&mut model, "text.claude", Ok(true));
        model.answer(Answer::ModelsLoaded {
            service: "claude",
            result: Err(TestFailure::Keychain(SecretError::Unreadable)),
        });
        assert_eq!(act(&mut model, TextAction::ReloadModels), [load("claude")]);
        assert_eq!(model.text().unwrap().list, ModelList::Loading);
        assert_eq!(model.text().unwrap().notice, None);
    }

    #[test]
    fn a_service_without_a_default_asks_for_a_model() {
        let (mut model, _) = opened();
        act(&mut model, TextAction::Choose("ollama"));
        let loaded = |models: &[&str]| Answer::ModelsLoaded {
            service: "ollama",
            result: Ok(models.iter().map(ToString::to_string).collect()),
        };
        model.answer(loaded(&[]));
        assert!(said(model.text().unwrap().notice).contains("no models yet"));
        model.answer(loaded(&["gemma4"]));
        assert!(said(model.text().unwrap().notice).contains("Choose a model"));
        act(&mut model, TextAction::SetModel("gemma4".into()));
        assert_eq!(model.text().unwrap().notice, None);
    }
}
