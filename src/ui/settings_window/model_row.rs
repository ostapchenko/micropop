//! The rows about a model: the field to search it with, and a feature's choice of its own.

use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, Message as _};
use objc2_app_kit::{NSStackView, NSStackViewDistribution, NSView};

use super::controls::{ActionButton, Send, menu};
use super::model_field::ModelField;
use crate::settings_model::{
    Action, Feature, ModelList, ModelsView, OwnModelAction, SettingsModel,
};
use crate::ui::components::button::Face;
use crate::ui::components::card::{Card, FIELD_WIDTH, entry, hint, notice, row};
use crate::ui::components::label::Label;
use crate::ui::components::layout::{line, set_width};
use crate::ui::components::notice::NoticeView;
use crate::ui::components::picker::Picker;
use crate::ui::components::spinner::Spinner;

/// The model of a provider, with how far the list of them is.
pub(super) struct ModelRow {
    view: Retained<NSStackView>,
    model: Retained<ModelField>,
    spinner: Spinner,
    retry: ActionButton,
    reload: Action,
    notice: NoticeView,
    help: Label,
}

impl ModelRow {
    /// A row that sends `choose` with the ID of a model, and `reload` to try again.
    pub(super) fn new(
        mtm: MainThreadMarker,
        send: &Send,
        choose: impl Fn(String) -> Action + 'static,
        reload: Action,
    ) -> Self {
        let spinner = Spinner::new(mtm, "Loading the models");
        let retry = ActionButton::push(mtm, send);
        let notice = notice(mtm);
        let help = hint(mtm, "");
        let model_hint = hint(mtm, "");
        model_hint.view().setHidden(false);
        let send = Rc::clone(send);
        let hint_view = model_hint.view().retain();
        let model = ModelField::new(mtm, model_hint, move |id| send(choose(id)));
        let [combo, plain] = model.views();
        // The field takes what the button leaves.
        let controls = line(mtm, &[combo, plain, retry.view()]);
        controls.setDistribution(NSStackViewDistribution::Fill);
        set_width(&controls, FIELD_WIDTH);
        let view = row(
            mtm,
            &[
                &entry(
                    mtm,
                    Label::new(mtm, "Model").view(),
                    &[spinner.view(), &controls],
                ),
                notice.view(),
                &hint_view,
                help.view(),
            ],
        );
        Self {
            view,
            model,
            spinner,
            retry,
            reload,
            notice,
            help,
        }
    }

    pub(super) fn view(&self) -> &NSStackView {
        &self.view
    }

    pub(super) fn render(&self, models: &ModelsView, can_change: bool) {
        self.spinner.set(models.list == ModelList::Loading);
        let again = || {
            (
                Face::new("Try Again", "arrow.clockwise"),
                self.reload.clone(),
            )
        };
        self.retry
            .set((models.list == ModelList::Unavailable).then(again));
        self.notice.set(models.notice.as_ref());
        self.help.set_or_hide(models.help);
        self.model.render(models, can_change);
    }
}

/// Which provider and model a feature uses.
pub(super) struct OwnModelCard {
    card: Card,
    feature: Feature,
    provider: Picker<Action>,
    model: ModelRow,
}

impl OwnModelCard {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send, feature: Feature) -> Self {
        let provider = menu(mtm, send, "Provider and model");
        let model = ModelRow::new(
            mtm,
            send,
            move |id| Action::OwnModel(feature, OwnModelAction::SetModel(id)),
            Action::OwnModel(feature, OwnModelAction::Reload),
        );
        let provider_row = row(
            mtm,
            &[&entry(
                mtm,
                Label::new(mtm, "Provider").view(),
                &[provider.view()],
            )],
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
            .map(|one| (one.name.to_owned(), choose(OwnModelAction::Choose(one.id))));
        let common = (
            "Same as in Text".to_owned(),
            choose(OwnModelAction::UseCommon),
        );
        self.provider
            .offer([common].into_iter().chain(own).collect());
        let shown = model.own_model(self.feature);
        let place = shown
            .provider
            .and_then(|id| services.iter().position(|one| one.id == id))
            .map_or(0, |place| place + 1);
        self.provider.select(Some(place));
        self.provider.view().setEnabled(model.can_change());
        self.model.view().setHidden(shown.models.is_none());
        if let Some(models) = &shown.models {
            self.model.render(models, model.can_change());
        }
    }
}
