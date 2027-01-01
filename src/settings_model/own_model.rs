//! The provider and model a feature uses in place of the ones on the Text page.

use super::models::{ModelList, ModelsView, Provider};
use super::text::{Text, TextInfo};
use super::{Effect, Pane, SettingsModel, Storage, TestFailure};
use crate::secrets::SecretError;
use crate::settings::{OwnModel, Settings, text_account};

/// A feature that writes with AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// Prompts.
    Prompts,
    /// Translations.
    Translation,
}

const FEATURES: [Feature; 2] = [Feature::Prompts, Feature::Translation];

/// What the owner did about a feature's model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnModelAction {
    /// Use what is chosen on the Text page.
    UseCommon,
    /// Use the provider with this ID.
    Choose(&'static str),
    /// Use the model of this ID, or the one chosen for the provider if it is empty.
    SetModel(String),
    /// Ask the provider for its models again.
    Reload,
}

/// What the rows about a feature's model show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnModelView {
    /// The ID of its provider; `None` while it uses the common one.
    pub provider: Option<&'static str>,
    /// The model's row, if it has a provider of its own.
    pub models: Option<ModelsView>,
}

/// What is known about the models of each feature's own provider.
#[derive(Debug, Default)]
pub(super) struct OwnModels {
    prompts: Text,
    translation: Text,
}

impl OwnModels {
    fn of(&mut self, feature: Feature) -> &mut Text {
        match feature {
            Feature::Prompts => &mut self.prompts,
            Feature::Translation => &mut self.translation,
        }
    }

    fn seen(&self, feature: Feature) -> &Text {
        match feature {
            Feature::Prompts => &self.prompts,
            Feature::Translation => &self.translation,
        }
    }
}

fn saved(settings: &Settings, feature: Feature) -> Option<&OwnModel> {
    match feature {
        Feature::Prompts => settings.prompts_model.as_ref(),
        Feature::Translation => settings.translation.model.as_ref(),
    }
}

fn saved_mut(settings: &mut Settings, feature: Feature) -> &mut Option<OwnModel> {
    match feature {
        Feature::Prompts => &mut settings.prompts_model,
        Feature::Translation => &mut settings.translation.model,
    }
}

impl SettingsModel {
    /// The feature's own provider; `None` if it uses the common one.
    fn own_service(&self, feature: Feature) -> Option<TextInfo> {
        let own = saved(&self.settings, feature)?;
        let mut services = self.text.services.iter();
        services.find(|service| service.id == own.provider).copied()
    }

    /// The rows about this feature's model.
    #[must_use]
    pub fn own_model(&self, feature: Feature) -> OwnModelView {
        let Some(service) = self.own_service(feature) else {
            return OwnModelView {
                provider: None,
                models: None,
            };
        };
        let known = self.own_models.seen(feature);
        let own = saved(&self.settings, feature).and_then(|own| own.model.as_deref());
        let common = self.settings.text_model(service.id);
        let fallback = common
            .map(|model| format!("{model} (as in Text)"))
            .or_else(|| service.default_label());
        let usable = self.storage != Storage::Loading;
        let text = known.view(&service, own.unwrap_or_default(), fallback, usable);
        let mut models = text.models;
        if models.list == ModelList::NeedsKey && !known.key.is_looking() {
            // The key has its place on the Text page.
            models.hint = format!("Save your {} key in Text first.", service.name);
        }
        OwnModelView {
            provider: Some(service.id),
            models: Some(models),
        }
    }

    pub(super) fn act_on_own_model(
        &mut self,
        feature: Feature,
        action: OwnModelAction,
    ) -> Vec<Effect> {
        match action {
            OwnModelAction::UseCommon => {
                self.change(|settings| *saved_mut(settings, feature) = None)
            }
            OwnModelAction::Choose(id) => {
                let mut effects = self.change(|settings| {
                    let own = saved_mut(settings, feature);
                    if own.as_ref().is_none_or(|own| own.provider != id) {
                        *own = Some(OwnModel {
                            provider: id.into(),
                            model: None,
                        });
                    }
                });
                if !effects.is_empty() {
                    effects.extend(self.look_up_own(feature));
                }
                effects
            }
            OwnModelAction::SetModel(model) => {
                let model = Some(model.trim().to_owned()).filter(|model| !model.is_empty());
                self.change(|settings| {
                    if let Some(own) = saved_mut(settings, feature) {
                        own.model = model;
                    }
                })
            }
            OwnModelAction::Reload => match self.own_service(feature) {
                Some(service) => self.own_models.of(feature).reload_models(&service),
                None => Vec::new(),
            },
        }
    }

    /// Finds out about the own provider of the feature whose page is on screen.
    pub(super) fn look_up_page(&mut self) -> Vec<Effect> {
        match self.pane {
            Pane::Prompts => self.look_up_own(Feature::Prompts),
            Pane::Translation => self.look_up_own(Feature::Translation),
            Pane::General | Pane::Dictation | Pane::Audio | Pane::Text | Pane::About => Vec::new(),
        }
    }

    fn look_up_own(&mut self, feature: Feature) -> Vec<Effect> {
        let Some(service) = self.own_service(feature) else {
            return Vec::new();
        };
        let known = self.own_models.of(feature);
        known.start_afresh();
        known.look_up(&service)
    }

    /// Takes in whether there is a key, for every feature that waits to know.
    pub(super) fn own_key_found(
        &mut self,
        account: &str,
        found: &Result<bool, SecretError>,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        for feature in FEATURES {
            if let Some(service) = self.own_service(feature)
                && text_account(service.id) == account
                && self.own_models.of(feature).key.is_looking()
            {
                let known = self.own_models.of(feature);
                effects.extend(known.key_found(&service, found.clone()));
            }
        }
        effects
    }

    /// Takes in a list of models, for every feature that waits for it.
    pub(super) fn own_models_loaded(
        &mut self,
        provider: Provider,
        result: &Result<Vec<String>, TestFailure>,
    ) {
        for feature in FEATURES {
            let wanted = self.own_service(feature);
            if wanted.is_some_and(|wanted| Provider::Text(wanted.id) == provider) {
                self.own_models.of(feature).models_loaded(result.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::unopened;
    use super::super::{Action, Answer};
    use super::*;

    const TRANSLATION: Feature = Feature::Translation;

    fn on_page() -> SettingsModel {
        let service = |id, name, needs_key, default_model| TextInfo {
            id,
            name,
            needs_key,
            default_model,
            models_help: "",
            help: "",
        };
        let mut model = unopened().with_text(vec![
            service("claude", "Claude", true, Some("big")),
            service("local", "Local", false, None),
        ]);
        model.loaded(Ok(Settings::default()));
        model.open();
        model.act(Action::ShowPane(Pane::Translation));
        model
    }

    fn act(model: &mut SettingsModel, action: OwnModelAction) -> Vec<Effect> {
        model.act(Action::OwnModel(TRANSLATION, action))
    }

    fn load(model: &mut SettingsModel, service: &'static str, models: &[&str]) {
        let result = Ok(models.iter().map(ToString::to_string).collect());
        let provider = Provider::Text(service);
        model.answer(Answer::ModelsLoaded { provider, result });
    }

    fn own(model: &SettingsModel) -> Option<OwnModel> {
        model.current()?.translation.model.clone()
    }

    #[test]
    fn a_feature_uses_the_common_model_until_it_gets_its_own() {
        let mut model = on_page();
        assert_eq!(model.own_model(TRANSLATION).provider, None);
        let effects = act(&mut model, OwnModelAction::Choose("local"));
        assert!(matches!(
            &*effects,
            [
                Effect::Store(_),
                Effect::LoadModels {
                    provider: Provider::Text("local")
                }
            ]
        ));
        load(&mut model, "local", &["small", "tiny"]);
        act(&mut model, OwnModelAction::SetModel("tiny".into()));
        let expected = OwnModel {
            provider: "local".into(),
            model: Some("tiny".into()),
        };
        assert_eq!(own(&model), Some(expected));
        let models = model.own_model(TRANSLATION).models.unwrap();
        assert_eq!(models.model, "tiny");
        assert_eq!(
            models.list,
            ModelList::Ready(vec!["small".into(), "tiny".into()])
        );
        let other = model.own_model(Feature::Prompts);
        assert_eq!(other.provider, None, "each feature for itself");

        act(&mut model, OwnModelAction::UseCommon);
        assert_eq!(own(&model), None);
    }

    #[test]
    fn a_missing_key_leads_to_the_text_page() {
        let mut model = on_page();
        act(&mut model, OwnModelAction::Choose("claude"));
        model.answer(Answer::KeyFound {
            account: "text.claude".into(),
            found: Ok(false),
        });
        let models = model.own_model(TRANSLATION).models.unwrap();
        assert_eq!(models.hint, "Save your Claude key in Text first.");
    }

    #[test]
    fn without_a_model_of_its_own_the_provider_s_is_named() {
        let mut model = on_page();
        act(&mut model, OwnModelAction::Choose("claude"));
        let placeholder = |model: &SettingsModel| {
            let models = model.own_model(TRANSLATION).models.unwrap();
            models.placeholder
        };
        assert_eq!(placeholder(&model), "big (default)");
        model.settings.set_text_model("claude", "other");
        assert_eq!(placeholder(&model), "other (as in Text)");
    }

    #[test]
    fn a_saved_provider_is_looked_up_when_the_page_opens() {
        let mut model = on_page();
        act(&mut model, OwnModelAction::Choose("local"));
        model.act(Action::ShowPane(Pane::General));
        assert_eq!(
            model.act(Action::ShowPane(Pane::Translation)),
            [Effect::LoadModels {
                provider: Provider::Text("local")
            }]
        );
    }
}
