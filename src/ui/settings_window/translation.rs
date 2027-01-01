//! The page about translating.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSTextField, NSView};
use objc2_foundation::NSString;

use super::Page;
use super::form::{Card, entry, hint, label, page, row, section, small, title};
use super::model_row::OwnModelCard;
use super::shortcut_row::ShortcutRow;
use super::switch::Switch;
use crate::config::behavior::MOST_LANGUAGES;
use crate::settings_model::{
    Action, Feature, SettingsModel, TONES, TranslationAction, TranslationView,
};
use crate::ui::settings_controls::{ActionButton, PopUp, Send};
use crate::ui::{column, line, name};

/// How many languages fit beside each other.
const IN_LINE: usize = 3;

/// The controls for the shortcut, the languages, how to translate, and the model.
pub(super) struct TranslationPage {
    view: Retained<NSStackView>,
    shortcut: ShortcutRow,
    takes_selection: Switch,
    languages: Languages,
    while_typing: Switch,
    tone: PopUp,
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
        let takes_selection = Switch::new(mtm, send, "Start with selected text", |on| {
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
                        &hint(
                            mtm,
                            "What is selected in the app in front is filled in, and sent at once \
                             if you translate while typing. Some apps don't share their \
                             selection.",
                        ),
                    ],
                ),
            ],
        );
        let languages = Languages::new(mtm, send);
        let while_typing = Switch::new(mtm, send, "Translate while typing", |on| {
            Action::Translation(TranslationAction::WhileTyping(on))
        });
        let tone = PopUp::choice(mtm, send);
        name(tone.view(), "Tone");
        let translating = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &while_typing.entry(mtm),
                        &hint(
                            mtm,
                            "Sends the text whenever you pause. Turned off, only Enter sends it, \
                             which costs less.",
                        ),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &entry(mtm, &label(mtm, "Tone"), &[tone.view()]),
                        &hint(
                            mtm,
                            "For languages that address people differently, such as tú and usted in \
                             Spanish.",
                        ),
                    ],
                ),
            ],
        );
        let model = OwnModelCard::new(mtm, send, Feature::Translation);
        let view = page(
            mtm,
            &[
                &title(mtm, "Translation"),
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
        self.tone.set(
            TONES
                .iter()
                .map(|(tone, title)| {
                    let set = TranslationAction::SetTone(*tone);
                    (*title, Action::Translation(set))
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
    /// One for each language there can be.
    chips: Vec<ActionButton>,
    /// The chips in lines.
    lines: Vec<Retained<NSStackView>>,
    add: PopUp,
    count: Retained<NSTextField>,
}

impl Languages {
    fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let chips: Vec<_> = (0..MOST_LANGUAGES)
            .map(|_| ActionButton::removable(mtm, send))
            .collect();
        let lines: Vec<_> = chips
            .chunks(IN_LINE)
            .map(|chips| {
                let buttons: Vec<&NSView> = chips.iter().map(|chip| &***chip.view()).collect();
                line(mtm, &buttons)
            })
            .collect();
        let rows: Vec<&NSView> = lines.iter().map(|line| &***line).collect();
        let add = PopUp::titled(mtm, "Add", send);
        name(add.view(), "Add a language");
        let count = small(mtm, "");
        let card = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &column(mtm, &rows),
                    &line(mtm, &[add.view(), &count]),
                    &hint(mtm, "Offered on both sides, in this order."),
                ],
            )],
        );
        Self {
            card,
            chips,
            lines,
            add,
            count,
        }
    }

    fn render(&self, shown: &TranslationView, can_change: bool) {
        let mut languages = shown.languages.iter();
        for chip in &self.chips {
            let language = languages.next();
            chip.set(language.map(|language| {
                let remove = TranslationAction::Remove(language.value);
                (language.label, Action::Translation(remove))
            }));
            if let Some(language) = language {
                name(chip.view(), &format!("Remove {}", language.label));
            }
            chip.view().setEnabled(can_change && shown.can_remove);
        }
        let count = shown.languages.len();
        for (place, line) in self.lines.iter().enumerate() {
            line.setHidden(place * IN_LINE >= count);
        }
        self.add.set(
            shown
                .more
                .iter()
                .map(|language| {
                    let add = TranslationAction::Add(language.value);
                    (language.label, Action::Translation(add))
                })
                .collect(),
        );
        self.add
            .view()
            .setEnabled(can_change && !shown.more.is_empty());
        let words = if shown.can_remove {
            format!("{count} of {MOST_LANGUAGES}")
        } else {
            format!("{count} of {MOST_LANGUAGES}. At least two are needed.")
        };
        self.count.setStringValue(&NSString::from_str(&words));
    }
}
