//! The controls for an option of a provider.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSTextField, NSView};
use objc2_foundation::NSString;

use super::form::{entry, hint, label, row, small};
use crate::services::{Mode, ModeText, OptionKind, OptionSpec};
use crate::settings_model::{Action, AudioAction, OptionView};
use crate::ui::settings_controls::{ActionButton, PopUp, Send};
use crate::ui::{line, name};

/// The controls for one option of a service.
pub(super) struct OptionRow {
    pub(super) spec: &'static OptionSpec,
    pub(super) view: Retained<NSStackView>,
    controls: OptionControls,
}

enum OptionControls {
    One(PopUp),
    UpTo {
        /// One for each way to use the choices, with what is said about it.
        modes: Vec<(ActionButton, ModeText)>,
        help: Retained<NSTextField>,
        /// One for each choice that can be chips at the same time.
        chips: Vec<ActionButton>,
        /// The row with these buttons.
        chip_row: Retained<NSStackView>,
        /// The row with the menu, shown only while picking.
        picker: Retained<NSStackView>,
        add: PopUp,
        count: Retained<NSTextField>,
        max: usize,
    },
}

impl OptionRow {
    pub(super) fn new(mtm: MainThreadMarker, spec: &'static OptionSpec, send: &Send) -> Self {
        let help = hint(mtm, spec.help);
        let (controls, view) = match spec.kind {
            OptionKind::One => {
                let menu = PopUp::choice(mtm, send);
                name(menu.view(), spec.label);
                let choice = entry(mtm, &label(mtm, spec.label), &[menu.view()]);
                let view = row(mtm, &[&choice, &help]);
                (OptionControls::One(menu), view)
            }
            OptionKind::UpTo {
                max,
                none,
                together,
                one_at_a_time,
            } => {
                let modes = [none, together, one_at_a_time]
                    .map(|text| (ActionButton::radio(mtm, send), text));
                let chips: Vec<_> = (0..max)
                    .map(|_| ActionButton::removable(mtm, send))
                    .collect();
                let add = PopUp::titled(mtm, "Add", send);
                name(add.view(), &format!("Add to {}", spec.label));
                let count = small(mtm, "");
                let picker = line(mtm, &[add.view(), &count]);
                let buttons: Vec<&NSView> = chips.iter().map(|button| &***button.view()).collect();
                let chip_row = line(mtm, &buttons);
                let view = row(
                    mtm,
                    &[
                        &label(mtm, spec.label),
                        modes[0].0.view(),
                        modes[1].0.view(),
                        modes[2].0.view(),
                        &chip_row,
                        &picker,
                        &help,
                    ],
                );
                let controls = OptionControls::UpTo {
                    modes: modes.into(),
                    help,
                    chips,
                    chip_row,
                    picker,
                    add,
                    count,
                    max,
                };
                (controls, view)
            }
        };
        Self {
            spec,
            view,
            controls,
        }
    }

    pub(super) fn render(&self, view: &OptionView, enabled: bool) {
        let option = self.spec.id;
        let pick = |value| Action::Audio(AudioAction::Pick { option, value });
        match &self.controls {
            OptionControls::One(menu) => {
                let choices = self.spec.choices.iter();
                menu.set(
                    choices
                        .clone()
                        .map(|choice| (choice.label, pick(choice.value)))
                        .collect(),
                );
                let mut choices = choices;
                menu.select(choices.position(|choice| view.chosen.first() == Some(choice)));
                menu.view().setEnabled(enabled);
            }
            OptionControls::UpTo {
                modes,
                help,
                chips,
                chip_row,
                picker,
                add,
                count,
                max,
            } => {
                let start = |one_at_a_time| {
                    Action::Audio(AudioAction::StartPicking {
                        option,
                        one_at_a_time,
                    })
                };
                let ways = [
                    (Mode::None, Action::Audio(AudioAction::PickNone(option))),
                    (Mode::Together, start(false)),
                    (Mode::OneAtATime, start(true)),
                ];
                for ((button, text), (mode, action)) in modes.iter().zip(ways) {
                    button.set(Some((text.label, action)));
                    button.set_on(view.mode == mode);
                    button.view().setEnabled(enabled);
                    if view.mode == mode {
                        help.setStringValue(&NSString::from_str(text.help));
                        help.setHidden(text.help.is_empty());
                    }
                }

                chip_row.setHidden(view.chosen.is_empty());
                let mut chosen = view.chosen.iter();
                for button in chips {
                    let choice = chosen.next();
                    button.set(choice.map(|choice| {
                        let value = choice.value;
                        (
                            choice.label,
                            Action::Audio(AudioAction::Unpick { option, value }),
                        )
                    }));
                    if let Some(choice) = choice {
                        name(button.view(), &format!("Remove {}", choice.label));
                    }
                    button.view().setEnabled(enabled);
                }

                let left = self.spec.choices.iter();
                add.set(
                    left.filter(|choice| !view.chosen.contains(choice))
                        .map(|choice| (choice.label, pick(choice.value)))
                        .collect(),
                );
                let words = match view.chosen.len() {
                    0 => {
                        let none = modes.first().map_or("", |(_, text)| text.label);
                        format!("Nothing chosen yet, so {none} is used.")
                    }
                    full if full == *max => {
                        format!("{full} of {max} chosen. Remove one to change.")
                    }
                    some => format!("{some} of {max} chosen"),
                };
                count.setStringValue(&NSString::from_str(&words));
                picker.setHidden(view.mode == Mode::None);
                add.view().setEnabled(enabled && view.chosen.len() < *max);
            }
        }
    }
}
