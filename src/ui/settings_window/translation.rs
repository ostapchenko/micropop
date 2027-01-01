//! The page about translating.

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{Send, menu, switch};
use super::model_row::OwnModelCard;
use super::shortcut_row::ShortcutRow;
use crate::config::behavior::MOST_LANGUAGES;
use crate::services::Choice;
use crate::settings_model::{
    Action, Feature, SettingsModel, TONES, TranslationAction, TranslationView,
};
use crate::ui::components::card::{Card, entry, hint, page, row, section};
use crate::ui::components::chips::Chips;
use crate::ui::components::label::Label;
use crate::ui::components::picker::Picker;
use crate::ui::components::switch::Switch;

/// The controls for the shortcut, the languages, how to translate, and the model.
pub(super) struct TranslationPage {
    view: Retained<NSStackView>,
    shortcut: ShortcutRow,
    takes_selection: Switch,
    languages: Languages,
    while_typing: Switch,
    tone: Picker<Action>,
    model: OwnModelCard,
}

impl TranslationPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let shortcut = ShortcutRow::new(
            mtm,
            send,
            Action::Translation(TranslationAction::Record),
            "Record a new translation shortcut",
            "Opens a translation in any app.",
        );
        let takes_selection = switch(mtm, send, "Start with selected text", |on| {
            Action::Translation(TranslationAction::TakeSelection(on))
        });
        let opening = Card::new(
            mtm,
            &[
                shortcut.view(),
                &row(
                    mtm,
                    &[
                        &takes_selection.entry(mtm),
                        hint(
                            mtm,
                            "What is selected in the app in front is filled in, and sent at once \
                             if you translate while typing. Some apps don't share their \
                             selection.",
                        )
                        .view(),
                    ],
                ),
            ],
        );
        let languages = Languages::new(mtm, send);
        let while_typing = switch(mtm, send, "Translate while typing", |on| {
            Action::Translation(TranslationAction::WhileTyping(on))
        });
        let tone = menu(mtm, send, "Tone");
        let translating = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &while_typing.entry(mtm),
                        hint(
                            mtm,
                            "Sends the text whenever you pause. Turned off, only Enter sends it, \
                             which costs less.",
                        )
                        .view(),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &entry(mtm, Label::new(mtm, "Tone").view(), &[tone.view()]),
                        hint(
                            mtm,
                            "For languages that address people differently, such as tú and usted in \
                             Spanish.",
                        )
                        .view(),
                    ],
                ),
            ],
        );
        let model = OwnModelCard::new(mtm, send, Feature::Translation);
        let view = page(
            mtm,
            &[
                Label::title(mtm, "Translation").view(),
                &section(mtm, "", opening.view(), ""),
                &section(mtm, "Languages", languages.card.view(), ""),
                &section(mtm, "Translating", translating.view(), ""),
                &section(
                    mtm,
                    "Model",
                    model.view(),
                    "A smaller model often translates just as well, and answers sooner.",
                ),
            ],
        );
        Self {
            view,
            shortcut,
            takes_selection,
            languages,
            while_typing,
            tone,
            model,
        }
    }
}

impl Page for TranslationPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let shown = model.translation();
        let can_change = model.can_change();
        self.shortcut.render(&shown.shortcut, can_change);
        self.takes_selection.set(shown.takes_selection, can_change);
        self.languages.render(&shown, can_change);
        self.while_typing.set(shown.while_typing, can_change);
        self.tone.offer(
            TONES
                .iter()
                .map(|(tone, title)| {
                    let set = TranslationAction::SetTone(*tone);
                    (title.to_string(), Action::Translation(set))
                })
                .collect(),
        );
        self.tone.select(shown.tone);
        self.tone.view().setEnabled(can_change);
        self.model.render(model);
    }
}

/// The languages to translate between.
struct Languages {
    card: Card,
    chips: Chips<&'static str>,
    hint: Label,
}

impl Languages {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let (adds, removes) = (Rc::clone(send), Rc::clone(send));
        let chips = Chips::new(
            mtm,
            "Add a language",
            move |value| adds(Action::Translation(TranslationAction::Add(value))),
            move |value| removes(Action::Translation(TranslationAction::Remove(value))),
        );
        let hint = hint(mtm, "");
        let card = Card::new(mtm, &[&row(mtm, &[chips.view(), hint.view()])]);
        Self { card, chips, hint }
    }

    fn render(&self, shown: &TranslationView, can_change: bool) {
        let titled = |language: &Choice| (language.label.to_owned(), language.value);
        self.chips.set(
            shown.languages.iter().map(titled).collect(),
            can_change && shown.can_remove,
            "",
        );
        self.chips.offer(
            shown.more.iter().map(titled).collect(),
            can_change,
            MOST_LANGUAGES,
        );
        self.hint.set_or_hide(if shown.can_remove {
            "Offered on both sides, in this order."
        } else {
            "Offered on both sides, in this order. At least two are needed."
        });
    }
}
