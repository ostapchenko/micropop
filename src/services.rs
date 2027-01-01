//! What the audio and text providers have in common.

use std::error::Error;
use std::fmt;

use crate::settings::OptionValues;

/// Why a service or the microphone could not do its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// No API key is saved for the service.
    NoKey,
    /// No model is chosen for the service.
    NoModel,
    /// The service refused the API key.
    KeyRejected,
    /// Micropop is not allowed to use the microphone.
    MicBlocked,
    /// There is no microphone to record from.
    NoMicrophone,
    /// The service could not be reached, or the connection was lost.
    Connection,
    /// The service reported an error of its own.
    Service,
}

/// A failure that can be shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What went wrong, for deciding what to offer.
    pub kind: FailureKind,
    /// The explanation on screen. It must never contain a key or dictated text.
    pub message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for Failure {}

/// One value an option can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// What is saved and given to the service.
    pub value: &'static str,
    /// What Settings shows.
    pub label: &'static str,
}

/// What Settings says about a way to use the choices of an option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeText {
    /// Its name.
    pub label: &'static str,
    /// An explanation, shown while it is chosen.
    pub help: &'static str,
}

/// How the choices of an option are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// None is picked.
    None,
    /// All that are picked, together.
    Together,
    /// One of them, which can be switched in the pop-up.
    OneAtATime,
}

/// What can be switched between in the pop-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switcher {
    /// The ID of the option.
    pub option: &'static str,
    /// The choices, at least two.
    pub choices: Vec<Choice>,
    /// The one in use.
    pub active: Choice,
}

/// An option a service offers, from which Settings builds its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionSpec {
    /// The name its values are saved under.
    pub id: &'static str,
    /// What Settings shows next to it.
    pub label: &'static str,
    /// The most that can be picked.
    pub max: usize,
    /// Picking none.
    pub none: ModeText,
    /// Using all that are picked together, if the service can.
    pub together: Option<ModeText>,
    /// Using one of them, which can be switched in the pop-up.
    pub one_at_a_time: ModeText,
    /// Everything that can be picked.
    pub choices: &'static [Choice],
    /// An explanation below the control; empty if none is needed.
    pub help: &'static str,
}

impl OptionSpec {
    /// The saved choices that can be used: known ones, each once, and no more than allowed.
    #[must_use]
    pub fn chosen(&self, saved: &OptionValues) -> Vec<Choice> {
        let mut chosen = Vec::new();
        for value in saved.get(self.id).into_iter().flatten() {
            if let Some(choice) = self.choices.iter().find(|choice| choice.value == value)
                && !chosen.contains(choice)
            {
                chosen.push(*choice);
            }
        }
        chosen.truncate(self.max);
        chosen
    }

    /// Whether several choices can be used together.
    #[must_use]
    pub fn can_mix(&self) -> bool {
        self.together.is_some()
    }

    /// The name the choice in use is saved under, which only one-at-a-time has.
    #[must_use]
    pub fn active_id(&self) -> String {
        format!("{}.active", self.id)
    }

    /// The one choice in use, if they are used one at a time.
    #[must_use]
    pub fn active(&self, saved: &OptionValues) -> Option<Choice> {
        let active = saved.get(&self.active_id())?.first();
        let chosen = self.chosen(saved);
        let found = chosen
            .iter()
            .find(|choice| Some(choice.value) == active.map(String::as_str));
        found.or(chosen.first()).copied()
    }
}

/// The options as a service gets them: where one choice is used at a time, only that one.
#[must_use]
pub fn in_use(specs: &[OptionSpec], saved: &OptionValues) -> OptionValues {
    let mut options = saved.clone();
    for spec in specs {
        options.remove(&spec.active_id());
        if let Some(active) = spec.active(saved) {
            options.insert(spec.id.into(), vec![active.value.into()]);
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_displays_its_message() {
        let failure = Failure {
            kind: FailureKind::Connection,
            message: "No connection".into(),
        };

        assert_eq!(failure.to_string(), "No connection");
    }

    const NO_TEXT: ModeText = ModeText {
        label: "",
        help: "",
    };

    #[test]
    fn one_at_a_time_gives_the_service_only_the_one_in_use() {
        let spec = letters(3);
        let values = |values: &[&str]| values.iter().map(ToString::to_string).collect::<Vec<_>>();
        let picked = |used: &[&str]| OptionValues::from([("letters".into(), values(used))]);
        let saved = picked(&["a", "b"]);
        assert_eq!(in_use(&[spec], &saved), saved);

        // One that is no longer picked gives way to the first.
        for (active, used) in [("b", "b"), ("c", "a"), ("?", "a")] {
            let mut saved = saved.clone();
            saved.insert("letters.active".into(), values(&[active]));
            assert_eq!(in_use(&[spec], &saved), picked(&[used]));
        }
    }

    const CHOICES: &[Choice] = &[
        Choice {
            value: "a",
            label: "A",
        },
        Choice {
            value: "b",
            label: "B",
        },
        Choice {
            value: "c",
            label: "C",
        },
    ];

    fn letters(max: usize) -> OptionSpec {
        OptionSpec {
            id: "letters",
            label: "Letters",
            max,
            none: NO_TEXT,
            together: Some(NO_TEXT),
            one_at_a_time: NO_TEXT,
            choices: CHOICES,
            help: "",
        }
    }

    #[test]
    fn unknown_repeated_and_excess_choices_are_left_out() {
        let chosen = |saved: &[&str]| {
            let saved = saved.iter().map(ToString::to_string).collect();
            let chosen = letters(2).chosen(&OptionValues::from([("letters".into(), saved)]));
            chosen.iter().map(|one| one.value).collect::<Vec<_>>()
        };
        assert_eq!(chosen(&["b", "?", "b", "a", "c"]), ["b", "a"]);
        assert_eq!(chosen(&["?"]), [""; 0]);
    }
}
