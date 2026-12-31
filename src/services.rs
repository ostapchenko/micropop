//! What the speech and conversation services have in common.

use std::error::Error;
use std::fmt;

use crate::settings::OptionValues;

/// Why a service or the microphone could not do its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// No API key is saved for the service.
    NoKey,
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

/// How many choices of an option can be picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    /// Exactly one.
    One,
    /// Any number up to a limit, including none.
    UpTo {
        /// The most that can be picked.
        max: usize,
        /// What Settings calls picking none.
        empty_label: &'static str,
    },
}

/// An option a service offers, from which Settings builds its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionSpec {
    /// The name its values are saved under.
    pub id: &'static str,
    /// What Settings shows next to it.
    pub label: &'static str,
    /// How many choices can be picked.
    pub kind: OptionKind,
    /// Everything that can be picked.
    pub choices: &'static [Choice],
    /// An explanation below the control; empty if none is needed.
    pub help: &'static str,
}

impl OptionSpec {
    /// The saved choices that can be used: known ones, each once, and no more than allowed.
    ///
    /// Where exactly one is needed, the first choice stands in for a missing one.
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
        match self.kind {
            OptionKind::One => {
                if chosen.is_empty() {
                    chosen.extend(self.choices.first());
                }
                chosen.truncate(1);
            }
            OptionKind::UpTo { max, .. } => chosen.truncate(max),
        }
        chosen
    }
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

    fn chosen(kind: OptionKind, saved: &[&str]) -> Vec<&'static str> {
        let spec = OptionSpec {
            id: "letters",
            label: "Letters",
            kind,
            choices: CHOICES,
            help: "",
        };
        let saved = saved.iter().map(ToString::to_string).collect();
        spec.chosen(&OptionValues::from([("letters".into(), saved)]))
            .iter()
            .map(|choice| choice.value)
            .collect()
    }

    #[test]
    fn unknown_repeated_and_excess_choices_are_left_out() {
        let kind = OptionKind::UpTo {
            max: 2,
            empty_label: "None",
        };
        assert_eq!(chosen(kind, &["b", "?", "b", "a", "c"]), ["b", "a"]);
        assert_eq!(chosen(kind, &["?"]), [""; 0]);
    }

    #[test]
    fn a_single_choice_falls_back_to_the_first() {
        assert_eq!(chosen(OptionKind::One, &["b", "c"]), ["b"]);
        assert_eq!(chosen(OptionKind::One, &["?"]), ["a"]);
        assert_eq!(chosen(OptionKind::One, &[]), ["a"]);
    }
}
