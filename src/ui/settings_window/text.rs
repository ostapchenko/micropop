//! The page about the provider that writes text.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSTextField, NSView};
use objc2_foundation::NSString;

use super::Page;
use super::form::{Card, entry, hint, label, page, row, section, title};
use super::key_row::{KeyActions, KeyRow};
use super::model_row::ModelRow;
use crate::settings_model::{Action, SettingsModel, TextAction};
use crate::ui::name;
use crate::ui::settings_controls::{PopUp, Send};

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
    model: ModelRow,
}

impl TextPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let service = PopUp::choice(mtm, send);
        name(service.view(), "Text provider");
        let help = hint(mtm, "");
        let key = KeyRow::new(mtm, send, KEY_ACTIONS);
        let model = ModelRow::new(
            mtm,
            send,
            |id| Action::Text(TextAction::SetModel(id)),
            Action::Text(TextAction::ReloadModels),
        );

        let service_row = row(
            mtm,
            &[
                &entry(mtm, &label(mtm, "Provider"), &[service.view()]),
                &help,
            ],
        );
        let card = Card::new(mtm, &[&service_row, key.view(), model.view()]);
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
        }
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
            let service = chosen.unwrap_or_default();
            self.model.render(service, text, model.can_change());
        }
    }
}
