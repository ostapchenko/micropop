//! What the General page shows, apart from opening at login.

use super::{Effect, SettingsModel};
use crate::notice::Notice;
use crate::settings::Theme;

/// The themes and what they are called.
pub const THEMES: &[(Theme, &str)] = &[
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
];

/// How long History can be kept, in days, and what that is called. `None` is forever.
pub const KEEP_CHOICES: &[(Option<u32>, &str)] = &[
    (Some(7), "7 days"),
    (Some(30), "30 days"),
    (Some(90), "90 days"),
    (Some(365), "1 year"),
    (None, "Forever"),
];

/// What the owner did on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneralAction {
    /// Be light or dark, or as macOS is.
    Theme(Theme),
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
    /// The place in [`THEMES`] of the chosen one.
    pub theme: Option<usize>,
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
            GeneralAction::Theme(theme) => self.change(|settings| settings.theme = theme),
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
        let theme = self.settings.theme;
        GeneralView {
            theme: THEMES.iter().position(|(known, _)| *known == theme),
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

    /// The place of this time in the menu.
    fn kept(days: Option<u32>) -> Option<usize> {
        KEEP_CHOICES.iter().position(|(known, _)| *known == days)
    }

    #[test]
    fn the_times_to_keep_history_go_from_the_shortest_to_forever() {
        let days = KEEP_CHOICES
            .iter()
            .map(|(days, _)| days.unwrap_or(u32::MAX));
        assert!(days.is_sorted());
    }

    fn keeping(days: Option<u32>) -> Settings {
        Settings {
            keep_days: days,
            ..Settings::default()
        }
    }

    #[test]
    fn the_page_shows_what_is_stored_and_stores_each_choice() {
        let mut model = opened(true);
        let mut stored = Settings::default();
        let shown = |model: &SettingsModel| {
            let view = model.general();
            (view.theme, view.plays_sounds, view.keep, view.question)
        };
        assert_eq!(shown(&model), (Some(0), false, kept(None), None));

        for (place, (theme, _)) in THEMES.iter().enumerate().rev() {
            stored.theme = *theme;
            let effects = act(&mut model, GeneralAction::Theme(*theme));
            assert_eq!(effects, [Effect::Store(stored.clone())]);
            assert_eq!(model.general().theme, Some(place));
        }
        stored.sounds = true;
        let effects = act(&mut model, GeneralAction::PlaySounds(true));
        assert_eq!(effects, [Effect::Store(stored)]);
        assert!(model.general().plays_sounds);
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
        assert_eq!(model.general().keep, kept(Some(30)));

        assert_eq!(act(&mut model, GeneralAction::CancelKeep), []);
        assert_eq!(model.general().keep, kept(None));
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
        for leave in [Action::ShowPane(Pane::Prompts), Action::Close] {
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
        assert_eq!(model.general().keep, kept(None));
    }
}
