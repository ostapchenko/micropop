//! The rules of one speech session: its live text and its time limits.

use std::time::{Duration, Instant};

use crate::audio::AudioEvent;
use crate::services::{Failure, FailureKind};
use crate::speech::transcript::Transcript;

/// How long the last words may take.
const LAST_WORDS_LIMIT: Duration = Duration::from_secs(2);
/// How long listening goes on without new words.
const IDLE_LIMIT: Duration = Duration::from_secs(120);

/// What a speech session tells the workflow using it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEvent {
    /// The whole live text, which has changed.
    Text(String),
    /// No new words have arrived for a long time.
    Idle,
    /// The session is over and the text is complete.
    Finished,
    /// The session is over because of an error.
    Failed(Failure),
}

enum Phase {
    Connecting {
        finish_requested: bool,
    },
    Listening {
        /// When the text last changed; `None` once `Idle` has been reported.
        quiet_since: Option<Instant>,
    },
    Finishing {
        since: Instant,
    },
    Ended,
}

/// The live text and time limits of one speech session.
pub struct SpeechCore {
    /// The service's name on screen.
    service: &'static str,
    transcript: Transcript,
    phase: Phase,
}

impl SpeechCore {
    /// A session that is still connecting to the service of this name.
    #[must_use]
    pub fn new(service: &'static str) -> Self {
        Self {
            service,
            transcript: Transcript::default(),
            phase: Phase::Connecting {
                finish_requested: false,
            },
        }
    }

    /// Takes in what the audio provider reported.
    pub fn audio(&mut self, event: AudioEvent, now: Instant) -> Option<SpeechEvent> {
        if matches!(self.phase, Phase::Ended) {
            return None;
        }
        match event {
            AudioEvent::Ready => {
                self.ready(now);
                None
            }
            AudioEvent::Interim(text) => {
                self.change_text(now, |transcript| transcript.interim(&text))
            }
            AudioEvent::Final(text) => self.change_text(now, |transcript| transcript.commit(&text)),
            AudioEvent::Finished => {
                self.phase = Phase::Ended;
                Some(SpeechEvent::Finished)
            }
            AudioEvent::CutOff => Some(self.end_unanswered()),
            AudioEvent::Failed(failure) => {
                self.phase = Phase::Ended;
                Some(SpeechEvent::Failed(failure))
            }
        }
    }

    /// Starts waiting for the last words.
    pub fn finish(&mut self, now: Instant) {
        match &mut self.phase {
            Phase::Connecting { finish_requested } => *finish_requested = true,
            Phase::Listening { .. } => self.phase = Phase::Finishing { since: now },
            Phase::Finishing { .. } | Phase::Ended => {}
        }
    }

    /// Goes on with another connection to the service. The text so far stays.
    pub fn restart(&mut self) {
        self.transcript.settle();
        self.phase = Phase::Connecting {
            finish_requested: false,
        };
    }

    /// Applies the time limits.
    pub fn tick(&mut self, now: Instant) -> Option<SpeechEvent> {
        match &mut self.phase {
            Phase::Listening { quiet_since } => {
                quiet_since.take_if(|since| now.duration_since(*since) >= IDLE_LIMIT)?;
                Some(SpeechEvent::Idle)
            }
            Phase::Finishing { since } if now.duration_since(*since) >= LAST_WORDS_LIMIT => {
                Some(self.end_unanswered())
            }
            Phase::Connecting { .. } | Phase::Finishing { .. } | Phase::Ended => None,
        }
    }

    /// Ends without the service saying that every result has arrived. The text so far is kept,
    /// but having none may mean that words were lost, which must not go unnoticed.
    fn end_unanswered(&mut self) -> SpeechEvent {
        self.phase = Phase::Ended;
        if self.transcript.text().is_empty() {
            SpeechEvent::Failed(Failure {
                kind: FailureKind::Connection,
                message: format!("{} did not answer in time.", self.service),
            })
        } else {
            SpeechEvent::Finished
        }
    }

    fn ready(&mut self, now: Instant) {
        if let Phase::Connecting { finish_requested } = self.phase {
            self.phase = if finish_requested {
                Phase::Finishing { since: now }
            } else {
                Phase::Listening {
                    quiet_since: Some(now),
                }
            };
        }
    }

    fn change_text(
        &mut self,
        now: Instant,
        change: impl FnOnce(&mut Transcript),
    ) -> Option<SpeechEvent> {
        let before = self.transcript.text();
        change(&mut self.transcript);
        let after = self.transcript.text();
        if after == before {
            return None;
        }
        if let Phase::Listening {
            quiet_since: Some(since),
        } = &mut self.phase
        {
            *since = now;
        }
        Some(SpeechEvent::Text(after))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn ms(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn ready(start: Instant) -> SpeechCore {
        let mut core = SpeechCore::new("Service");
        assert_eq!(core.audio(AudioEvent::Ready, start), None);
        core
    }

    fn interim(text: &str) -> AudioEvent {
        AudioEvent::Interim(text.into())
    }

    fn final_phrase(text: &str) -> AudioEvent {
        AudioEvent::Final(text.into())
    }

    fn live(text: &str) -> SpeechEvent {
        SpeechEvent::Text(text.into())
    }

    fn failure() -> Failure {
        Failure {
            kind: FailureKind::Connection,
            message: "Connection lost".into(),
        }
    }

    #[test]
    fn each_change_gives_the_whole_live_text() {
        let start = Instant::now();
        let mut core = ready(start);

        assert_eq!(core.audio(interim("hel"), start), Some(live("hel")));
        assert_eq!(
            core.audio(final_phrase("Hello"), start),
            Some(live("Hello"))
        );
        assert_eq!(
            core.audio(interim("there"), start),
            Some(live("Hello there"))
        );
    }

    #[test]
    fn the_service_finishing_ends_the_session() {
        let start = Instant::now();
        let mut core = ready(start);

        assert_eq!(
            core.audio(AudioEvent::Finished, start),
            Some(SpeechEvent::Finished)
        );
    }

    #[test]
    fn a_service_failure_ends_the_session() {
        let start = Instant::now();
        let mut core = ready(start);

        assert_eq!(
            core.audio(AudioEvent::Failed(failure()), start),
            Some(SpeechEvent::Failed(failure()))
        );
    }

    fn unanswered() -> SpeechEvent {
        SpeechEvent::Failed(Failure {
            kind: FailureKind::Connection,
            message: "Service did not answer in time.".into(),
        })
    }

    #[test]
    fn deadline() {
        let start = Instant::now();
        let mut core = ready(start);
        core.audio(interim("hello"), start);
        core.finish(ms(start, 1_000));

        assert_eq!(core.tick(ms(start, 2_900)), None);
        assert_eq!(core.tick(ms(start, 3_000)), Some(SpeechEvent::Finished));
    }

    #[test]
    fn finishing_again_does_not_move_the_deadline() {
        let start = Instant::now();
        let mut core = ready(start);
        core.finish(start);
        core.finish(ms(start, 1_500));

        assert_eq!(core.tick(ms(start, 2_000)), Some(unanswered()));
    }

    #[test]
    fn without_text_a_missing_answer_is_a_failure() {
        let start = Instant::now();
        let silent = ready(start);
        let mut retracted = ready(start);
        retracted.audio(interim("um"), start);
        retracted.audio(final_phrase(""), start);

        for mut core in [silent, retracted] {
            core.finish(start);
            assert_eq!(core.tick(ms(start, 2_000)), Some(unanswered()));
        }

        let mut core = ready(start);
        core.finish(start);
        assert_eq!(core.audio(AudioEvent::CutOff, start), Some(unanswered()));
    }

    #[test]
    fn with_text_a_missing_answer_completes_the_session() {
        let start = Instant::now();
        let mut core = ready(start);
        core.audio(interim("hello"), start);
        core.finish(start);

        assert_eq!(
            core.audio(AudioEvent::CutOff, start),
            Some(SpeechEvent::Finished)
        );
    }

    #[test]
    fn last_words_arrive_without_moving_the_deadline() {
        let start = Instant::now();
        let mut core = ready(start);
        core.finish(start);

        assert_eq!(
            core.audio(interim("bye"), ms(start, 1_900)),
            Some(live("bye"))
        );
        assert_eq!(core.tick(ms(start, 2_000)), Some(SpeechEvent::Finished));
    }

    #[test]
    fn deadline_waits_for_ready() {
        let start = Instant::now();
        let mut core = SpeechCore::new("Service");
        core.finish(start);

        assert_eq!(core.tick(ms(start, 5_000)), None);
        assert_eq!(core.audio(AudioEvent::Ready, ms(start, 5_000)), None);
        assert_eq!(core.tick(ms(start, 6_900)), None);
        assert_eq!(core.tick(ms(start, 7_000)), Some(unanswered()));
    }

    #[test]
    fn idle() {
        let start = Instant::now();
        let mut core = ready(start);
        core.audio(interim("hello"), ms(start, 10_000));

        assert_eq!(core.tick(ms(start, 129_900)), None);
        assert_eq!(core.tick(ms(start, 130_000)), Some(SpeechEvent::Idle));
        assert_eq!(core.tick(ms(start, 300_000)), None);
        core.audio(interim("hello again"), ms(start, 300_000));
        assert_eq!(core.tick(ms(start, 600_000)), None);
    }

    #[test]
    fn idle_does_not_count_the_time_before_ready() {
        let start = Instant::now();
        let mut core = SpeechCore::new("Service");

        assert_eq!(core.tick(ms(start, 500_000)), None);
        core.audio(AudioEvent::Ready, ms(start, 500_000));
        assert_eq!(core.tick(ms(start, 619_900)), None);
        assert_eq!(core.tick(ms(start, 620_000)), Some(SpeechEvent::Idle));
    }

    #[test]
    fn a_repeated_interim_changes_nothing() {
        let start = Instant::now();
        let mut core = ready(start);
        core.audio(interim("hello"), start);

        assert_eq!(core.audio(interim("hello"), ms(start, 60_000)), None);
        assert_eq!(core.tick(ms(start, 120_000)), Some(SpeechEvent::Idle));
    }

    #[test]
    fn one_ending() {
        let start = Instant::now();
        let by_service = {
            let mut core = ready(start);
            core.audio(AudioEvent::Finished, start);
            core
        };
        let by_failure = {
            let mut core = ready(start);
            core.audio(AudioEvent::Failed(failure()), start);
            core
        };
        let by_deadline = {
            let mut core = ready(start);
            core.finish(start);
            core.tick(ms(start, 2_000));
            core
        };

        for mut core in [by_service, by_failure, by_deadline] {
            let later = ms(start, 3_000);
            for event in [
                AudioEvent::Ready,
                interim("late"),
                final_phrase("late"),
                AudioEvent::Finished,
                AudioEvent::CutOff,
                AudioEvent::Failed(failure()),
            ] {
                assert_eq!(core.audio(event, later), None);
            }
            core.finish(later);
            assert_eq!(core.tick(ms(start, 500_000)), None);
        }
    }
}
