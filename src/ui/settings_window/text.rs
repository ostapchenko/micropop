//! The page about the provider that writes text.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSControlSize, NSProgressIndicator, NSProgressIndicatorStyle, NSStackView, NSTextField, NSView,
};
use objc2_foundation::NSString;

use super::Page;
use super::form::{Card, entry, hint, label, notice, page, row, section, title};
use super::key_row::{KeyActions, KeyRow};
use super::model_field::ModelField;
use crate::settings_model::{Action, ModelList, SettingsModel, TextAction, TextView};
use crate::ui::name;
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, PopUp, Send};

const KEY_ACTIONS: KeyActions = KeyActions {
    edit: |empty| Action::Text(TextAction::EditKey { empty }),
    test: |key| Action::Text(TextAction::TestKey(key)),
    save: |key| Action::Text(TextAction::SaveKey(key)),
};

/// The controls for the text provider, its key and its model.
pub(super) struct TextPage {
    view: Retained<NSStackView>,
    service: PopUp,
    help: Retained<NSTextField>,
    key: KeyRow,
    model: Retained<ModelField>,
    spinner: Retained<NSProgressIndicator>,
    retry: ActionButton,
    notice: NoticeView,
}

impl TextPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let service = PopUp::choice(mtm, send);
        name(service.view(), "Text provider");
        let help = hint(mtm, "");
        let key = KeyRow::new(mtm, send, KEY_ACTIONS);
        let spinner = NSProgressIndicator::new(mtm);
        spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        spinner.setControlSize(NSControlSize::Small);
        spinner.setDisplayedWhenStopped(false);
        name(&spinner, "Loading the models");
        let retry = ActionButton::push(mtm, send);
        let notice = notice(mtm);
        let model_hint = hint(mtm, "");
        model_hint.setHidden(false);
        let model = ModelField::new(mtm, model_hint.clone(), Rc::clone(send));
        let [combo, plain] = model.views();

        let service_row = row(
            mtm,
            &[
                &entry(mtm, &label(mtm, "Provider"), &[service.view()]),
                &help,
            ],
        );
        let model_row = row(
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
        let card = Card::new(mtm, &[&service_row, key.view(), &model_row]);
        let view = page(
            mtm,
            &[
                &title(mtm, "Text"),
                &section(
                    mtm,
                    "",
                    card.view(),
                    "Writes the answers, wherever you use AI. Your text is sent only when you ask \
                     for it. Changes apply from the next request; the key is saved only when you \
                     click Save.",
                ),
            ],
        );
        Self {
            view,
            service,
            help,
            key,
            model,
            spinner,
            retry,
            notice,
        }
    }

    fn render_model(&self, service: &str, text: &TextView, can_change: bool) {
        // SAFETY: a missing sender is allowed.
        unsafe {
            if text.list == ModelList::Loading {
                self.spinner.startAnimation(None);
            } else {
                self.spinner.stopAnimation(None);
            }
        }
        let again = || ("Try Again", Action::Text(TextAction::ReloadModels));
        self.retry
            .set((text.list == ModelList::Unavailable).then(again));
        self.notice.set(text.notice.as_ref());
        self.model.render(service, text, can_change);
    }
}

impl Page for TextPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let services = model.text_services();
        self.service.set(
            services
                .iter()
                .map(|service| {
                    let choose = TextAction::Choose(service.id);
                    (service.name, Action::Text(choose))
                })
                .collect(),
        );
        let chosen = model.text_service().map(|service| service.id);
        let place = services
            .iter()
            .position(|service| Some(service.id) == chosen);
        self.service.select(place);
        self.service.view().setEnabled(model.can_choose_text());

        let text = model.text();
        let key = text.as_ref().and_then(|text| text.key.as_ref());
        self.key.view().setHidden(key.is_none());
        if let Some(key) = key {
            self.key.render(key);
        }
        let help = text.as_ref().map_or("", |text| text.help);
        self.help.setStringValue(&NSString::from_str(help));
        self.help.setHidden(help.is_empty());
        if let Some(text) = &text {
            self.render_model(chosen.unwrap_or_default(), text, model.can_change());
        }
    }
}
