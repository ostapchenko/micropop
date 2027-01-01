//! The models of a provider in Settings, and the search among them.

use super::key::{Key, TestFailure};
use super::{Effect, problem, sentence};
use crate::notice::Notice;
use crate::settings::{audio_account, text_account};

/// A provider that has models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// The audio provider with this ID.
    Audio(&'static str),
    /// The text provider with this ID.
    Text(&'static str),
}

impl Provider {
    /// The name its key and options are saved under.
    #[must_use]
    pub fn account(self) -> String {
        match self {
            Self::Audio(id) => audio_account(id),
            Self::Text(id) => text_account(id),
        }
    }
}

/// What the row about the model shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsView {
    /// Whose models they are.
    pub provider: Provider,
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
    /// What to know before choosing; empty if nothing is needed.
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

/// What is known about the models of a provider.
#[derive(Debug, Default)]
pub(super) enum Models {
    #[default]
    Unknown,
    Loading,
    Loaded(Vec<String>),
    Failed(String),
}

impl Models {
    pub(super) fn load(&mut self, provider: Provider) -> Vec<Effect> {
        *self = Self::Loading;
        vec![Effect::LoadModels { provider }]
    }

    /// Loads the models once more, unless that is going on.
    pub(super) fn reload(&mut self, provider: Provider) -> Vec<Effect> {
        if matches!(self, Self::Loading) {
            Vec::new()
        } else {
            self.load(provider)
        }
    }

    pub(super) fn loaded(&mut self, result: Result<Vec<String>, TestFailure>) {
        *self = match result {
            Ok(models) => Self::Loaded(models),
            Err(TestFailure::NoKey) => Self::Unknown,
            Err(TestFailure::Keychain(error)) => Self::Failed(sentence(&error)),
            Err(TestFailure::Service(failure)) => Self::Failed(failure.message),
        };
    }

    /// The row. Without a model, `fallback` says which one is used. `name` is the provider's on
    /// screen, and `key` the one it needs for the list.
    pub(super) fn view(
        &self,
        provider: Provider,
        name: &str,
        key: &Key,
        model: &str,
        fallback: Option<String>,
    ) -> ModelsView {
        let (list, hint, notice) = match self {
            Self::Unknown if key.is_looking() => (
                ModelList::NeedsKey,
                "Waiting for the Keychain…".into(),
                None,
            ),
            Self::Unknown => (
                ModelList::NeedsKey,
                format!("Save your {name} key above, and the models you can use appear here."),
                None,
            ),
            Self::Loading => (
                ModelList::Loading,
                format!("Loading the list of models from {name}…"),
                None,
            ),
            Self::Loaded(models) if models.is_empty() => (
                ModelList::Unavailable,
                "Install a model, then try again.".into(),
                Some(Notice::Warning(format!("{name} has no models yet."))),
            ),
            Self::Loaded(models) => {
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
            Self::Failed(reason) => (
                ModelList::Unavailable,
                "Try again, or type the name of a model.".into(),
                Some(problem(format!(
                    "The list of models could not be loaded. {reason}"
                ))),
            ),
        };
        ModelsView {
            provider,
            model: model.into(),
            placeholder: fallback.unwrap_or_else(|| "Choose a model".into()),
            list,
            hint,
            notice,
            help: "",
        }
    }
}

/// The default model as it is shown where none is chosen.
pub(super) fn default_label(model: &str) -> String {
    format!("{model} (default)")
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
    use super::*;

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
}
