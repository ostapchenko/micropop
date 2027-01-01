//! The audio provider in Settings: its key and its options.

use std::collections::BTreeMap;

use super::key::{Key, KeyView};
use super::models::{Models, ModelsView, Provider, default_label};
use super::{Effect, SettingsModel, Storage};
use crate::audio::AudioService;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Choice, Mode, OptionSpec, Switcher};
use crate::settings::{OptionValues, audio_account};

/// What Settings needs to know about an audio provider.
#[derive(Debug, Clone, Copy)]
pub struct AudioInfo {
    /// The name it is saved under.
    pub id: &'static str,
    /// The name on screen.
    pub name: &'static str,
    /// What can be chosen.
    pub options: &'static [OptionSpec],
    /// Whether it works only with an API key.
    pub needs_key: bool,
    /// The model used until another is chosen; `None` if there are none to choose from.
    pub default_model: Option<&'static str>,
    /// What to know before choosing a model; empty if nothing is needed.
    pub models_help: &'static str,
    /// What to know about it; empty if nothing is needed.
    pub help: &'static str,
}

impl From<&dyn AudioService> for AudioInfo {
    fn from(service: &dyn AudioService) -> Self {
        Self {
            id: service.id(),
            name: service.name(),
            options: service.options(),
            needs_key: service.needs_key(),
            default_model: service.default_model(),
            models_help: service.models_help(),
            help: service.help(),
        }
    }
}

/// What the owner did with the audio provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioAction {
    /// Use the service with this ID.
    Choose(&'static str),
    /// Pick a value of an option.
    Pick {
        /// The option's ID.
        option: &'static str,
        /// The choice's value.
        value: &'static str,
    },
    /// Use the choices of an option together or one at a time. Before anything is picked, show
    /// what can be.
    StartPicking {
        /// The option's ID.
        option: &'static str,
        /// Whether only one of them is used at a time.
        one_at_a_time: bool,
    },
    /// Take back one picked value.
    Unpick {
        /// The option's ID.
        option: &'static str,
        /// The choice's value.
        value: &'static str,
    },
    /// Move one picked value to another place among them.
    Move {
        /// The option's ID.
        option: &'static str,
        /// The choice's value.
        value: &'static str,
        /// The place it goes to.
        to: usize,
    },
    /// Pick nothing for the option with this ID.
    PickNone(&'static str),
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

/// What the row of an option shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionView {
    /// The option.
    pub spec: &'static OptionSpec,
    /// What is picked.
    pub chosen: Vec<Choice>,
    /// How they are used. Only of interest where none may be picked.
    pub mode: Mode,
}

/// Everything about the audio provider but which one is chosen.
#[derive(Debug)]
pub(super) struct Audio {
    services: Vec<AudioInfo>,
    /// Options whose choices are offered although none is picked, and how they will be used.
    pub(super) picking: BTreeMap<&'static str, Mode>,
    pub(super) key: Key,
    pub(super) models: Models,
}

impl Audio {
    pub(super) fn new(services: Vec<AudioInfo>) -> Self {
        Self {
            services,
            picking: BTreeMap::new(),
            key: Key::default(),
            models: Models::default(),
        }
    }

    /// Forgets what is known about the service, for another one or another window.
    pub(super) fn start_afresh(&mut self) {
        self.key.start_afresh();
        self.models = Models::default();
    }
}

impl SettingsModel {
    pub(super) fn act_on_audio(&mut self, action: AudioAction) -> Vec<Effect> {
        match action {
            AudioAction::Choose(id) => self.choose_audio(id),
            AudioAction::Pick { option, value } => self.pick(option, value),
            AudioAction::StartPicking {
                option,
                one_at_a_time,
            } => {
                if !self.can_change() {
                    return Vec::new();
                }
                let mode = if one_at_a_time {
                    Mode::OneAtATime
                } else {
                    Mode::Together
                };
                self.audio.picking.insert(option, mode);
                let chosen = self.chosen(option);
                if chosen.is_empty() {
                    return Vec::new();
                }
                self.save_option(option, &chosen, mode)
            }
            AudioAction::Unpick { option, value } => {
                let mut values = self.chosen(option);
                values.retain(|chosen| *chosen != value);
                self.set_option(option, &values)
            }
            AudioAction::Move { option, value, to } => {
                let mut values = self.chosen(option);
                let from = values.iter().position(|chosen| *chosen == value);
                let Some(from) = from.filter(|_| to < values.len()) else {
                    return Vec::new();
                };
                let moved = values.remove(from);
                values.insert(to, moved);
                self.set_option(option, &values)
            }
            AudioAction::PickNone(option) => self.set_option(option, &[]),
            AudioAction::EditKey { empty } => {
                self.audio.key.edit(empty);
                Vec::new()
            }
            AudioAction::TestKey(key) => self.test_key(key),
            AudioAction::SaveKey(key) => self.save_key(key),
            AudioAction::SetModel(model) => match self.account() {
                Some(account) => self.change(|settings| settings.set_model(account, model.trim())),
                None => Vec::new(),
            },
            AudioAction::ReloadModels if self.audio.key.is_present() => {
                self.with_audio_models(Models::reload)
            }
            AudioAction::ReloadModels => Vec::new(),
        }
    }

    /// The services to choose from.
    #[must_use]
    pub fn audio_services(&self) -> &[AudioInfo] {
        &self.audio.services
    }

    /// The chosen service; `None` if the saved one does not exist.
    #[must_use]
    pub fn audio_service(&self) -> Option<&AudioInfo> {
        self.audio
            .services
            .iter()
            .find(|service| service.id == self.settings.audio)
    }

    /// Whether another service can be chosen now. The key of this one may still be on its way.
    #[must_use]
    pub fn can_choose_audio(&self) -> bool {
        // The key of the voice would get this row, or one of its own.
        self.can_change() && !self.audio.key.is_saving() && !self.voice.key.is_saving()
    }

    /// The rows of the chosen service's options.
    #[must_use]
    pub fn options(&self) -> Vec<OptionView> {
        let Some(service) = self.audio_service() else {
            return Vec::new();
        };
        let saved = self.saved_options(service.id);
        service
            .options
            .iter()
            .map(|spec| {
                let chosen = spec.chosen(&saved);
                let mode = if chosen.is_empty() {
                    self.audio
                        .picking
                        .get(spec.id)
                        .copied()
                        .unwrap_or(Mode::None)
                } else if spec.active(&saved).is_some() || !spec.can_mix() {
                    Mode::OneAtATime
                } else {
                    Mode::Together
                };
                OptionView { spec, chosen, mode }
            })
            .collect()
    }

    /// The model's row; `None` if the chosen service has none to choose from.
    #[must_use]
    pub fn audio_models(&self) -> Option<ModelsView> {
        let service = self.audio_service()?;
        let fallback = default_label(service.default_model?);
        let provider = Provider::Audio(service.id);
        let model = self.settings.model(&provider.account()).unwrap_or_default();
        let (models, key) = (&self.audio.models, &self.audio.key);
        let mut view = models.view(provider, service.name, key, model, Some(fallback));
        view.help = service.models_help;
        Some(view)
    }

    /// Takes in whether there is a key, and asks for the models with it.
    pub(super) fn audio_key_found(&mut self, found: Result<bool, SecretError>) -> Vec<Effect> {
        self.audio.key.found(found);
        self.load_audio_models()
    }

    /// The effects, and what went wrong.
    pub(super) fn audio_key_saved(
        &mut self,
        result: Result<(), SecretError>,
    ) -> (Vec<Effect>, Option<String>) {
        let trouble = self.audio.key.saved(result);
        let effects = if trouble.is_none() && self.open {
            self.load_audio_models()
        } else {
            self.audio.models = Models::default();
            Vec::new()
        };
        (effects, trouble)
    }

    fn load_audio_models(&mut self) -> Vec<Effect> {
        if self.audio.key.is_present() {
            self.with_audio_models(Models::load)
        } else {
            self.audio.models = Models::default();
            Vec::new()
        }
    }

    /// Does this with the models of the chosen service, if it has any.
    fn with_audio_models(
        &mut self,
        load: impl FnOnce(&mut Models, Provider) -> Vec<Effect>,
    ) -> Vec<Effect> {
        let service = self.audio_service();
        match service.filter(|service| service.default_model.is_some()) {
            Some(service) => {
                let provider = Provider::Audio(service.id);
                load(&mut self.audio.models, provider)
            }
            None => Vec::new(),
        }
    }

    /// The key's row.
    #[must_use]
    pub fn audio_key(&self) -> KeyView {
        self.audio.key.view(self.key_is_usable())
    }

    /// Keys are not part of the stored settings, so they work even if those are unreadable.
    fn key_is_usable(&self) -> bool {
        self.storage != Storage::Loading
            && self
                .audio_service()
                .is_some_and(|service| service.needs_key)
    }

    /// The name the chosen service's key and options are saved under.
    pub(super) fn account(&self) -> Option<String> {
        self.audio_service()
            .map(|service| audio_account(service.id))
    }

    fn saved_options(&self, service: &str) -> OptionValues {
        self.settings
            .options
            .get(&audio_account(service))
            .cloned()
            .unwrap_or_default()
    }

    /// The usable values of an option of the chosen service.
    fn chosen(&self, option: &str) -> Vec<&'static str> {
        self.options()
            .iter()
            .filter(|view| view.spec.id == option)
            .flat_map(|view| &view.chosen)
            .map(|choice| choice.value)
            .collect()
    }

    fn choose_audio(&mut self, id: &'static str) -> Vec<Effect> {
        if !self.can_choose_audio() {
            return Vec::new();
        }
        let mut effects = self.change(|settings| settings.audio = id.into());
        if !effects.is_empty() {
            self.audio.picking.clear();
            self.audio.start_afresh();
            effects.extend(self.find_key());
            effects.extend(self.start_voice_key());
        }
        effects
    }

    fn pick(&mut self, option: &'static str, value: &'static str) -> Vec<Effect> {
        let views = self.options();
        let Some(view) = views.iter().find(|view| view.spec.id == option) else {
            return Vec::new();
        };
        let mut values = self.chosen(option);
        if values.len() >= view.spec.max || values.contains(&value) {
            return Vec::new();
        }
        values.push(value);
        self.set_option(option, &values)
    }

    fn set_option(&mut self, option: &'static str, values: &[&str]) -> Vec<Effect> {
        if values.is_empty() {
            self.audio.picking.remove(option);
        }
        let views = self.options();
        let view = views.iter().find(|view| view.spec.id == option);
        let mode = view.map_or(Mode::None, |view| view.mode);
        self.save_option(option, values, mode)
    }

    fn save_option(&mut self, option: &'static str, values: &[&str], mode: Mode) -> Vec<Effect> {
        let (Some(account), Some(spec)) = (self.account(), self.spec(option)) else {
            return Vec::new();
        };
        self.change(|settings| {
            let options = settings.options.entry(account).or_default();
            if values.is_empty() {
                options.remove(option);
            } else {
                let values = values.iter().map(ToString::to_string).collect();
                options.insert(option.into(), values);
            }
            let active = spec.active(options);
            options.remove(&spec.active_id());
            if mode == Mode::OneAtATime
                && let Some(value) = active
                    .map(|choice| choice.value)
                    .or(values.first().copied())
            {
                options.insert(spec.active_id(), vec![value.into()]);
            }
        })
    }

    fn spec(&self, option: &str) -> Option<&'static OptionSpec> {
        let options = self.audio_service()?.options;
        options.iter().find(|spec| spec.id == option)
    }

    /// What the pop-up can switch between, if the owner uses several choices one at a time.
    #[must_use]
    pub fn switcher(&self) -> Option<Switcher> {
        let service = self.audio_service()?;
        let saved = self.saved_options(service.id);
        service.options.iter().find_map(|spec| {
            let active = spec.active(&saved)?;
            let choices = spec.chosen(&saved);
            (choices.len() > 1).then_some(Switcher {
                option: spec.id,
                choices,
                active,
            })
        })
    }

    /// Uses this one of the [`switcher`](Self::switcher)'s choices from now on.
    pub fn switch_to(&mut self, value: &str) -> Vec<Effect> {
        let (Some(account), Some(switcher)) = (self.account(), self.switcher()) else {
            return Vec::new();
        };
        let (Some(spec), true) = (
            self.spec(switcher.option),
            switcher.choices.iter().any(|choice| choice.value == value),
        ) else {
            return Vec::new();
        };
        self.change(|settings| {
            let options = settings.options.entry(account).or_default();
            options.insert(spec.active_id(), vec![value.into()]);
        })
    }

    pub(super) fn find_key(&self) -> Vec<Effect> {
        let needed = self.audio_service().is_some_and(|one| one.needs_key);
        self.account()
            .filter(|_| needed)
            .map(|account| Effect::FindKey { account })
            .into_iter()
            .collect()
    }

    fn test_key(&mut self, typed: ApiKey) -> Vec<Effect> {
        let Some(service) = self
            .audio_service()
            .filter(|_| self.key_is_usable())
            .copied()
        else {
            return Vec::new();
        };
        let test = self.audio.key.test(typed);
        test.map(|(test, key)| Effect::TestAudioKey {
            test,
            service: service.id,
            key,
        })
        .into_iter()
        .collect()
    }

    fn save_key(&mut self, key: ApiKey) -> Vec<Effect> {
        match self.account().filter(|_| self.key_is_usable()) {
            Some(account) if self.audio.key.save(&key) => vec![Effect::SaveKey { account, key }],
            Some(_) | None => Vec::new(),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::models::ModelList;
    use super::super::tests::{choice, find, opened, opened_with, unopened};
    use super::super::{Action, Answer};
    use super::*;
    use crate::settings::Settings;

    pub(in crate::settings_model) fn with_languages(codes: &[&str]) -> Settings {
        let codes = codes.iter().map(ToString::to_string).collect();
        let options = OptionValues::from([("languages".into(), codes)]);
        Settings {
            options: [("audio.macos".to_owned(), options)].into(),
            ..Settings::default()
        }
    }

    pub(in crate::settings_model) fn pick(value: &'static str) -> Action {
        Action::Audio(AudioAction::Pick {
            option: "languages",
            value,
        })
    }

    fn unpick(value: &'static str) -> Action {
        Action::Audio(AudioAction::Unpick {
            option: "languages",
            value,
        })
    }

    /// The saved languages of a service in the settings in use.
    pub(in crate::settings_model) fn saved_languages(
        model: &SettingsModel,
        account: &str,
    ) -> Vec<String> {
        model
            .current()
            .and_then(|settings| settings.options.get(account)?.get("languages").cloned())
            .unwrap_or_default()
    }

    fn languages(model: &SettingsModel) -> OptionView {
        model.options().remove(0)
    }

    #[test]
    fn languages_are_switched_between_in_the_order_they_are_moved_to() {
        let option = "languages";
        let mut model = opened(false);
        for value in ["en", "uk", "de"] {
            model.act(pick(value));
        }
        model.act(Action::Audio(AudioAction::StartPicking {
            option,
            one_at_a_time: true,
        }));
        let go = |value, to| Action::Audio(AudioAction::Move { option, value, to });

        assert_eq!(model.act(go("de", 0)).len(), 1);

        let switcher = model.switcher().unwrap();
        let order: Vec<_> = switcher.choices.iter().map(|one| one.value).collect();
        assert_eq!(order, ["de", "en", "uk"]);
        assert_eq!(switcher.active.value, "en", "the one in use stays");
        for nowhere in [go("de", 0), go("de", 3), go("fr", 0)] {
            assert_eq!(model.act(nowhere), []);
        }
    }

    #[test]
    fn a_fourth_language_is_refused() {
        let mut model = opened(false);
        for value in ["en", "uk", "de"] {
            assert_eq!(model.act(pick(value)).len(), 1, "{value} is stored");
        }

        assert_eq!(model.act(pick("fr")), []);

        assert_eq!(saved_languages(&model, "audio.macos"), ["en", "uk", "de"]);
    }

    #[test]
    fn removing_the_last_language_returns_to_automatic() {
        let mut model = opened_with(with_languages(&["en", "uk"]), false);
        model.act(unpick("en"));
        assert_eq!(languages(&model).mode, Mode::Together);

        let effects = model.act(unpick("uk"));

        assert!(matches!(effects.as_slice(), [Effect::Store(_)]));
        assert_eq!(languages(&model).mode, Mode::None);
        assert_eq!(saved_languages(&model, "audio.macos"), [""; 0]);
    }

    #[test]
    fn choosing_without_picking_anything_stays_automatic() {
        let mut model = opened(false);

        assert_eq!(model.act(use_languages(false)), []);
        assert_eq!(languages(&model).mode, Mode::Together);
        assert_eq!(model.current(), Some(&Settings::default()));

        model.act(Action::Close);
        model.open();
        assert_eq!(languages(&model).mode, Mode::None);
    }

    #[test]
    fn automatic_takes_back_every_language() {
        let mut model = opened_with(with_languages(&["en", "uk"]), false);
        model.act(Action::Audio(AudioAction::PickNone("languages")));
        assert_eq!(saved_languages(&model, "audio.macos"), [""; 0]);
        assert_eq!(languages(&model).mode, Mode::None);
    }

    fn use_languages(one_at_a_time: bool) -> Action {
        Action::Audio(AudioAction::StartPicking {
            option: "languages",
            one_at_a_time,
        })
    }

    fn active(model: &SettingsModel) -> Option<&'static str> {
        model.switcher().map(|switcher| switcher.active.value)
    }

    #[test]
    fn languages_used_one_at_a_time_start_with_the_first_and_remember_the_last() {
        let mut model = opened(false);
        assert_eq!(model.act(use_languages(true)), []);
        assert_eq!(languages(&model).mode, Mode::OneAtATime);
        model.act(pick("en"));
        assert_eq!(model.switcher(), None, "nothing to switch to yet");
        model.act(pick("uk"));
        assert_eq!(active(&model), Some("en"));

        assert!(matches!(
            model.switch_to("uk").as_slice(),
            [Effect::Store(_)]
        ));
        assert_eq!(active(&model), Some("uk"));
        assert_eq!(model.switch_to("uk"), []);
        assert_eq!(model.switch_to("de"), [], "not one of them");
        model.act(pick("de"));
        assert_eq!(active(&model), Some("uk"));

        model.act(unpick("uk"));
        assert_eq!(active(&model), Some("en"));
        assert_eq!(languages(&model).mode, Mode::OneAtATime);
    }

    #[test]
    fn the_way_languages_are_used_changes_without_picking_them_again() {
        let mut model = opened_with(with_languages(&["en", "uk"]), false);
        assert_eq!(languages(&model).mode, Mode::Together);
        assert_eq!(model.switcher(), None);

        assert_eq!(model.act(use_languages(true)).len(), 1);
        assert_eq!(active(&model), Some("en"));
        model.act(use_languages(false));
        assert_eq!(languages(&model).mode, Mode::Together);
        assert_eq!(saved_languages(&model, "audio.macos"), ["en", "uk"]);

        model.act(use_languages(true));
        model.act(Action::Audio(AudioAction::PickNone("languages")));
        assert_eq!(languages(&model).mode, Mode::None);
        model.act(pick("en"));
        assert_eq!(languages(&model).mode, Mode::Together);
    }

    #[test]
    fn options_are_kept_per_service() {
        let mut model = opened(false);
        model.act(pick("en"));
        model.act(Action::Audio(AudioAction::Choose("echo")));
        assert_eq!(languages(&model).chosen, []);
        model.act(pick("uk"));

        model.act(Action::Audio(AudioAction::Choose("macos")));

        assert_eq!(languages(&model).chosen, [choice("en", "English")]);
        assert_eq!(saved_languages(&model, "audio.echo"), ["uk"]);
    }

    #[test]
    fn models_are_loaded_with_the_key_and_one_can_be_chosen() {
        let provider = Provider::Audio("echo");
        let account = || "audio.echo".to_owned();
        let mut model = opened(true);
        assert_eq!(model.audio_models(), None, "it has none to choose from");
        model.act(Action::Audio(AudioAction::Choose("echo")));
        assert_eq!(model.audio_models().unwrap().list, ModelList::NeedsKey);
        assert_eq!(model.act(Action::Audio(AudioAction::ReloadModels)), []);

        let found = Ok(true);
        let account_found = account();
        let effects = model.answer(Answer::KeyFound {
            account: account_found,
            found,
        });
        assert_eq!(effects, [Effect::LoadModels { provider }]);
        assert_eq!(model.audio_models().unwrap().list, ModelList::Loading);

        // The list of a text provider of the same name is another one.
        for provider in [Provider::Text("echo"), provider] {
            let models = match provider {
                Provider::Audio(_) => vec!["big".into(), "small".into()],
                Provider::Text(_) => vec!["writer".into()],
            };
            let result = Ok(models);
            model.answer(Answer::ModelsLoaded { provider, result });
        }
        model.act(Action::Audio(AudioAction::SetModel(" small ".into())));
        let view = model.audio_models().unwrap();
        let listed = ModelList::Ready(vec!["big".into(), "small".into()]);
        assert_eq!((view.model.as_str(), view.list), ("small", listed));
        assert_eq!(view.placeholder, "big (default)");
        let saved = &model.current().unwrap().options[&account()];
        assert_eq!(saved["model"], ["small"]);

        model.act(Action::Audio(AudioAction::SetModel(String::new())));
        assert_eq!(model.audio_models().unwrap().model, "");
    }

    #[test]
    fn models_follow_the_key() {
        let mut model = opened(true);
        model.act(Action::Audio(AudioAction::Choose("echo")));
        find(&mut model, "audio.echo", Ok(false));
        let mut save = |key: &str| {
            let empty = key.is_empty();
            model.act(Action::Audio(AudioAction::EditKey { empty }));
            model.act(Action::Audio(AudioAction::SaveKey(ApiKey::new(key))));
            let effects = model.answer(Answer::KeySaved {
                account: "audio.echo".into(),
                result: Ok(()),
            });
            (effects, model.audio_models().unwrap().list)
        };
        let provider = Provider::Audio("echo");
        let loading = (vec![Effect::LoadModels { provider }], ModelList::Loading);
        assert_eq!(save("new"), loading);
        assert_eq!(save(""), (Vec::new(), ModelList::NeedsKey));
    }

    #[test]
    fn duplicate_and_unknown_saved_languages_are_not_shown_and_go_with_the_next_change() {
        let mut model = opened_with(with_languages(&["en", "xx", "en"]), false);
        assert_eq!(languages(&model).chosen, [choice("en", "English")]);

        model.act(pick("uk"));

        assert_eq!(saved_languages(&model, "audio.macos"), ["en", "uk"]);
    }

    #[test]
    fn a_saved_service_that_does_not_exist_leaves_the_choice_open() {
        let settings = Settings {
            audio: "gone".into(),
            ..Settings::default()
        };
        let mut model = unopened();
        model.loaded(Ok(settings));
        assert_eq!(model.open(), []);
        assert!(model.audio_service().is_none());
        assert_eq!(model.options(), []);
        assert!(!model.audio_key().can_edit);

        model.act(Action::Audio(AudioAction::Choose("echo")));

        assert_eq!(model.current().unwrap().audio, "echo");
    }
}
