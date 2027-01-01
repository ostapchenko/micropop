//! What the General page shows, apart from opening at login.

use super::{Effect, SettingsModel};
use crate::notice::Notice;

/// How long History can be kept, in days, and what that is called. `None` is forever.
pub const KEEP_CHOICES: &[(Option<u32>, &str)] = &[
    (None, "Forever"),
    (Some(365), "1 year"),
    (Some(90), "90 days"),
    (Some(30), "30 days"),
    (Some(7), "7 days"),
];

/// What the owner did on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneralAction {
    /// Play sounds when listening starts and stops, or stay silent.
    PlaySounds(bool),
    /// Keep History for this many days; `None` is forever.
    Keep(Option<u32>),
    /// Delete what the shorter time leaves out.
    ConfirmKeep,
    /// Keep History as long as before after all.
    CancelKeep,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralView {
    /// Whether listening can be heard to start and stop.
    pub plays_sounds: bool,
    /// The place in [`KEEP_CHOICES`] of how long History is kept, or would be.
    pub keep: Option<usize>,
    /// The question whether to delete what a shorter time leaves out.
    pub question: Option<Notice>,
}

impl SettingsModel {
    pub(super) fn act_on_general(&mut self, action: GeneralAction) -> Vec<Effect> {
        let asked = self.shorter_keep.take();
        match action {
            GeneralAction::PlaySounds(on) => self.change(|settings| settings.sounds = on),
            GeneralAction::Keep(days) => {
                let forever = u32::MAX;
                let now = self.settings.keep_days.unwrap_or(forever);
                match days {
                    // What is deleted does not come back, so a slip in the menu is not enough.
                    Some(shorter) if shorter < now && self.can_change() => {
                        self.shorter_keep = days;
                        Vec::new()
                    }
                    Some(_) | None => self.change(|settings| settings.keep_days = days),
                }
            }
            GeneralAction::ConfirmKeep => {
                if asked.is_none() {
                    return Vec::new();
                }
                let mut effects = self.change(|settings| settings.keep_days = asked);
                effects.push(Effect::DeleteOld);
                effects
            }
            GeneralAction::CancelKeep => Vec::new(),
        }
    }

    /// The General page.
    #[must_use]
    pub fn general(&self) -> GeneralView {
        let days = self.shorter_keep.or(self.settings.keep_days);
        let keep = KEEP_CHOICES.iter().position(|(known, _)| *known == days);
        let time = keep.and_then(|place| KEEP_CHOICES.get(place));
        GeneralView {
            plays_sounds: self.settings.sounds,
            keep,
            question: self.shorter_keep.and(time).map(|(_, time)| {
                Notice::Warning(format!(
                    "Delete everything in History older than {time}? This can't be undone."
                ))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{opened, unreadable};
    use super::super::{Action, Pane};
    use super::*;
    use crate::settings::Settings;

    fn act(model: &mut SettingsModel, action: GeneralAction) -> Vec<Effect> {
        model.act(Action::General(action))
    }

    fn keeping(days: Option<u32>) -> Settings {
        Settings {
            keep_days: days,
            ..Settings::default()
        }
    }

    #[test]
    fn history_is_kept_forever_and_a_dictation_starts_without_a_sound_at_first() {
        let view = opened(true).general();
        assert!(!view.plays_sounds && opened(true).dictates_when_opened());
        assert_eq!((view.keep, view.question), (Some(0), None));
    }

    #[test]
    fn the_switches_are_stored() {
        let mut model = opened(true);
        let silent = Settings {
            dictate_when_opened: false,
            ..Settings::default()
        };
        let effects = model.act(Action::DictateWhenOpened(false));
        assert_eq!(effects, [Effect::Store(silent.clone())]);
        let effects = act(&mut model, GeneralAction::PlaySounds(true));
        let both = Settings {
            sounds: true,
            ..silent
        };
        assert_eq!(effects, [Effect::Store(both)]);
    }

    #[test]
    fn a_shorter_time_deletes_only_after_a_question() {
        let mut model = opened(true);
        assert_eq!(act(&mut model, GeneralAction::ConfirmKeep), []);
        assert_eq!(act(&mut model, GeneralAction::Keep(Some(30))), []);
        let Some(Notice::Warning(text)) = model.general().question else {
            panic!("nothing is asked");
        };
        assert!(text.contains("older than 30 days"), "{text}");
        assert_eq!(model.general().keep, Some(3));

        assert_eq!(act(&mut model, GeneralAction::CancelKeep), []);
        assert_eq!(model.general().keep, Some(0));
        assert_eq!(act(&mut model, GeneralAction::ConfirmKeep), []);

        act(&mut model, GeneralAction::Keep(Some(30)));
        assert_eq!(
            act(&mut model, GeneralAction::ConfirmKeep),
            [Effect::Store(keeping(Some(30))), Effect::DeleteOld]
        );
        assert_eq!(model.general().question, None);
    }

    #[test]
    fn a_longer_time_needs_no_question() {
        let mut model = opened(true);
        act(&mut model, GeneralAction::Keep(Some(7)));
        act(&mut model, GeneralAction::ConfirmKeep);
        assert_eq!(
            act(&mut model, GeneralAction::Keep(Some(90))),
            [Effect::Store(keeping(Some(90)))]
        );
        assert_eq!(
            act(&mut model, GeneralAction::Keep(None)),
            [Effect::Store(keeping(None))]
        );
    }

    #[test]
    fn leaving_the_page_or_closing_answers_the_question_with_no() {
        for leave in [Action::ShowPane(Pane::Conversations), Action::Close] {
            let mut model = opened(true);
            act(&mut model, GeneralAction::Keep(Some(7)));
            model.act(leave);
            assert_eq!(model.general().question, None);
            assert_eq!(act(&mut model, GeneralAction::ConfirmKeep), []);
        }
    }

    #[test]
    fn nothing_is_deleted_while_the_stored_settings_are_unreadable() {
        let mut model = unreadable();
        assert_eq!(act(&mut model, GeneralAction::Keep(Some(7))), []);
        assert_eq!(act(&mut model, GeneralAction::ConfirmKeep), []);
        assert_eq!(model.general().keep, Some(0));
    }
}
