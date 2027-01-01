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
use crate::settings_model::{Action, Feature, SettingsModel, TONES, TranslationAction};
use crate::ui::components::card::{Card, entry, hint, on_card, page, row, section, section_with};
use crate::ui::components::label::Label;
use crate::ui::components::pick_list::{PickList, Picked};
use crate::ui::components::picker::Picker;
use crate::ui::components::switch::Switch;

/// The controls for the shortcut, the languages, how to translate, and the model.
pub(super) struct TranslationPage {
    view: Retained<NSStackView>,
    shortcut: ShortcutRow,
    takes_selection: Switch,
    languages: PickList<&'static str>,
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
        let languages = language_list(mtm, send);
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
                &section_with(
                    mtm,
                    "Languages",
                    &[languages.head()],
                    &on_card(mtm, languages.view()),
                    "Offered on both sides, in this order. Drag to change it. At least two are \
                     needed.",
                ),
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
        let titled = |one: &Choice| (one.label.to_owned(), one.value);
        let languages = shown.languages.iter().map(titled).collect();
        self.languages.set(&languages, can_change, shown.can_remove);
        let more = shown.more.iter().map(titled).collect();
        self.languages.offer(more, can_change, MOST_LANGUAGES);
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

/// The languages to translate between, in the owner's order.
fn language_list(mtm: MainThreadMarker, send: &Send) -> PickList<&'static str> {
    let send = Rc::clone(send);
    PickList::new(mtm, "Add a language", move |picked| {
        send(Action::Translation(match picked {
            Picked::Added(language) => TranslationAction::Add(language),
            Picked::Removed(language) => TranslationAction::Remove(language),
            Picked::Moved(language, to) => TranslationAction::Move { language, to },
        }));
    })
}
