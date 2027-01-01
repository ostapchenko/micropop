//! The rows about a model: the field to search it with, and a feature's choice of its own.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSControlSize, NSProgressIndicator, NSProgressIndicatorStyle, NSStackView, NSView,
};

use super::form::{Card, entry, hint, label, notice, row};
use super::model_field::ModelField;
use crate::settings_model::{Action, Feature, ModelList, OwnModelAction, SettingsModel, TextView};
use crate::ui::name;
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, PopUp, Send};

/// The model of a provider, with how far the list of them is.
pub(super) struct ModelRow {
    view: Retained<NSStackView>,
    model: Retained<ModelField>,
    spinner: Retained<NSProgressIndicator>,
    retry: ActionButton,
    reload: Action,
    notice: NoticeView,
}

impl ModelRow {
    /// A row that sends `choose` with the ID of a model, and `reload` to try again.
    pub(super) fn new(
        mtm: MainThreadMarker,
        send: &Send,
        choose: impl Fn(String) -> Action + 'static,
        reload: Action,
    ) -> Self {
        let spinner = NSProgressIndicator::new(mtm);
        spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        spinner.setControlSize(NSControlSize::Small);
        spinner.setDisplayedWhenStopped(false);
        name(&spinner, "Loading the models");
        let retry = ActionButton::push(mtm, send);
        let notice = notice(mtm);
        let model_hint = hint(mtm, "");
        model_hint.setHidden(false);
        let send = Rc::clone(send);
        let model = ModelField::new(mtm, model_hint.clone(), move |id| send(choose(id)));
        let [combo, plain] = model.views();
        let view = row(
            mtm,
            &[
                &entry(
                    mtm,
                    &label(mtm, "Model"),
                    &[&spinner, combo, plain, retry.view()],
                ),
                notice.view(),
                &model_hint,
            ],
        );
        Self {
            view,
            model,
            spinner,
            retry,
            reload,
            notice,
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, service: &str, text: &TextView, can_change: bool) {
        // SAFETY: a missing sender is allowed.
        unsafe {
            if text.list == ModelList::Loading {
                self.spinner.startAnimation(None);
            } else {
                self.spinner.stopAnimation(None);
            }
        }
        let again = || ("Try Again", self.reload.clone());
        self.retry
            .set((text.list == ModelList::Unavailable).then(again));
        self.notice.set(text.notice.as_ref());
        self.model.render(service, text, can_change);
    }
}

/// Which provider and model a feature uses.
pub(super) struct OwnModelCard {
    card: Card,
    feature: Feature,
    provider: PopUp,
    model: ModelRow,
}

impl OwnModelCard {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send, feature: Feature) -> Self {
        let provider = PopUp::choice(mtm, send);
        name(provider.view(), "Provider and model");
        let model = ModelRow::new(
            mtm,
            send,
            move |id| Action::OwnModel(feature, OwnModelAction::SetModel(id)),
            Action::OwnModel(feature, OwnModelAction::Reload),
        );
        let provider_row = row(
            mtm,
            &[&entry(mtm, &label(mtm, "Provider"), &[provider.view()])],
        );
        let card = Card::new(mtm, &[&provider_row, model.view()]);
        Self {
            card,
            feature,
            provider,
            model,
        }
    }

    pub(super) fn view(&self) -> &NSView {
        self.card.view()
    }

    pub(super) fn render(&self, model: &SettingsModel) {
        let choose = |action| Action::OwnModel(self.feature, action);
        let services = model.text_services();
        let own = services
            .iter()
            .map(|one| (one.name, choose(OwnModelAction::Choose(one.id))));
        let common = ("Same as in Text", choose(OwnModelAction::UseCommon));
        self.provider.set([common].into_iter().chain(own).collect());
        let shown = model.own_model(self.feature);
        let place = shown
            .provider
            .and_then(|id| services.iter().position(|one| one.id == id))
            .map_or(0, |place| place + 1);
        self.provider.select(Some(place));
        self.provider.view().setEnabled(model.can_change());
        self.model.view().setHidden(shown.text.is_none());
        if let (Some(id), Some(text)) = (shown.provider, &shown.text) {
            self.model.render(id, text, model.can_change());
        }
    }
}
