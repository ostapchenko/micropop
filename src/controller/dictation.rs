//! Runs the dictation in the pop-up.

use std::time::{Instant, SystemTime};

use crate::dictation::{Dictation, Effect, Event, State};
use crate::store::DictationEntry;
use crate::ui::dictation_popup::Stage;
use crate::voice::Passage;

use super::audio::Microphone;
use super::inserting::Leaving;
use super::{Controller, FirstDictation, Open, Platform, Popup, Work};

impl<P: Platform> Controller<P> {
    /// The shortcut opens a dictation, or finishes and inserts the open one. One that failed or
    /// has no text is only brought forward. Elsewhere it is the microphone button.
    pub(crate) fn shortcut_pressed(&mut self, now: Instant) {
        if self.toggles_microphone() {
            return self.toggle_microphone(now);
        }
        let submits = self.open.as_ref().is_some_and(|open| {
            let complete = open.dictation().is_some_and(|dictation| {
                *dictation.state() == State::Finished && !dictation.text().is_empty()
            });
            matches!(open.leaving, Leaving::No) && (open.work.is_live() || complete)
        });
        if submits {
            // The owner may have gone to another app meanwhile. Until the last words are there, the
            // keys are for the pop-up again.
            let live = self.open.as_ref().is_some_and(|open| open.work.is_live());
            if live && !self.platform.has_keyboard(Popup::Dictation) {
                self.platform.focus(Popup::Dictation);
            }
            self.handle(Event::Submit, now);
        } else {
            self.start_dictation(now);
        }
    }

    /// Opens a dictation in place of any conversation, or returns to the open one.
    pub(crate) fn start_dictation(&mut self, now: Instant) {
        if let Some(open) = &self.open {
            match (&open.leaving, &open.work) {
                // Showing the pop-up now would make it the target of its own typing.
                (Leaving::Hidden { .. } | Leaving::Typing { .. }, _) => return,
                (_, Work::Dictation { .. }) => return self.platform.focus(Popup::Dictation),
                (_, Work::Conversation(_) | Work::Translation(_)) => self.dismiss(now),
            }
        }
        // Until the settings are loaded it can only be noted.
        if self.settings.current().is_none() {
            self.first_dictation = FirstDictation::Asked;
            return;
        }
        let session = self.next_session();
        let work = Work::Dictation {
            dictation: Dictation::new(now),
            entry: DictationEntry::new(SystemTime::now()),
        };
        self.open = Some(Open::new(session, work));
        self.show_languages();
        self.render();
        self.platform.show(Popup::Dictation);
        self.start_listening(now);
    }

    /// Takes in what the owner did in the pop-up.
    pub(crate) fn popup_event(&mut self, event: Event, now: Instant) {
        let Some(open) = &self.open else { return };
        let Work::Dictation { entry, .. } = &open.work else {
            return;
        };
        let wanted = match open.leaving {
            Leaving::No => true,
            // Another Enter must not insert twice, and an edit would not be inserted.
            Leaving::WhenEnterIsUp => matches!(event, Event::Escape | Event::Copy { .. }),
            Leaving::Hidden { .. } | Leaving::Typing { .. } => false,
        };
        if wanted {
            if let Event::Edited(_) = event {
                self.platform.note_edit(entry);
            }
            self.handle(event, now);
        }
    }

    /// Tells the open dictation, if there is one.
    pub(super) fn handle(&mut self, event: Event, now: Instant) {
        let Some(Open {
            work: Work::Dictation { dictation, .. },
            ..
        }) = &mut self.open
        else {
            return;
        };
        for effect in dictation.handle(event, now) {
            self.carry_out(effect, now);
        }
        self.stop_outdated_reading();
        self.finish_unopened(now);
    }

    pub(super) fn carry_out(&mut self, effect: Effect, now: Instant) {
        let Some(Open {
            work: Work::Dictation { entry, .. },
            ..
        }) = &self.open
        else {
            return;
        };
        match effect {
            Effect::Render => self.render(),
            Effect::FinishSpeech => self.finish_speech(),
            Effect::CancelSpeech => self.cancel_speech(),
            Effect::Save { text, status } => self.platform.save(entry, text, status),
            Effect::Discard => self.platform.discard(entry),
            Effect::CopyText(text) => {
                if let Err(error) = self.platform.copy(&text) {
                    // The pop-up is closing, so this is for the next one.
                    self.warnings
                        .push(format!("{error}. The last dictation is in History."));
                }
            }
            Effect::Listen => self.listen_to(Passage::Dictation, None),
            Effect::Insert(text) => self.insert(text, now),
            Effect::Close => self.close_popup(),
        }
    }
}

/// What the pop-up says is going on. Only it needs to know whether listening has begun.
pub(super) fn stage<S>(microphone: &Microphone<S>, state: &State) -> Stage {
    match (state, microphone) {
        (State::Listening, Microphone::Asking(_)) => Stage::WaitingForPermission,
        (State::Listening, Microphone::NotOpened(_) | Microphone::Opening | Microphone::Off) => {
            Stage::Starting
        }
        (State::Listening, Microphone::On(_))
        | (State::Finishing { .. } | State::Finished | State::Failed(_) | State::Closed, _) => {
            Stage::Running(state.clone())
        }
    }
}
