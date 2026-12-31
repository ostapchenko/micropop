//! Carries out what the pop-up's microphone menu asks for.

use super::{Controller, Microphone, Platform, Session, current};
use crate::dictation::State;
use crate::microphones::{Device, Devices, MenuEvent};
use crate::services::Failure;

impl<P: Platform> Controller<P> {
    /// Takes in what the owner did with the menu.
    pub(crate) fn microphone_menu(&mut self, event: MenuEvent) {
        match event {
            MenuEvent::Opened => self.platform.load_microphones(),
            MenuEvent::Chosen(device) => {
                self.keep_microphone(device);
                self.set_microphone_notice(None);
                self.switch_microphone();
            }
        }
    }

    /// Takes in which microphones are connected.
    pub(crate) fn microphones_loaded(&mut self, devices: Devices) {
        let chosen = self.chosen_microphone();
        let missing = |devices: &Devices| chosen.as_ref().filter(|chosen| !devices.has(chosen));
        let was_missing = self.devices.as_ref().and_then(missing).is_some();
        let live = self
            .open
            .as_ref()
            .is_some_and(|open| open.dictation.is_live());
        let missing = missing(&devices).cloned();
        // Without any microphone the dictation fails, and says so itself.
        let notice = missing
            .as_ref()
            .filter(|_| live && !devices.all.is_empty())
            .map(|device| {
                format!(
                    "{} is not connected, so the system default is used.",
                    device.name
                )
            });
        self.devices = Some(devices);
        self.show_microphones();
        if notice.is_some() {
            self.set_microphone_notice(notice);
        } else if was_missing && missing.is_none() {
            self.set_microphone_notice(None);
            self.switch_microphone();
        }
    }

    /// Takes in whether listening goes on with the microphone that was asked for.
    pub(crate) fn microphone_switched(
        &mut self,
        session: Session,
        device: Option<Device>,
        switched: Result<(), Failure>,
    ) {
        let chosen = self.chosen_microphone();
        let Some(open) = current(&mut self.open, session) else {
            return;
        };
        match switched {
            Ok(()) => open.device = device,
            // A later choice is still being tried, and has the last word.
            Err(_) if chosen != device => {}
            Err(failure) => {
                let previous = open.device.clone();
                self.keep_microphone(previous);
                self.set_microphone_notice(Some(format!(
                    "{} The previous microphone is still in use.",
                    failure.message
                )));
            }
        }
    }

    /// Has a listening dictation go on with the chosen microphone.
    pub(super) fn switch_microphone(&mut self) {
        let device = self.chosen_microphone();
        let Some(open) = &self.open else { return };
        if let (State::Listening, Microphone::On(speech)) =
            (open.dictation.state(), &open.microphone)
        {
            self.platform
                .switch_microphone(open.session, speech, device);
        }
    }

    pub(super) fn chosen_microphone(&self) -> Option<Device> {
        self.settings.current()?.microphone.clone()
    }

    /// Remembers this choice and shows it in the menu.
    fn keep_microphone(&mut self, device: Option<Device>) {
        let effects = self.settings.choose_microphone(device);
        self.carry_out_settings(effects);
        self.show_microphones();
    }

    fn show_microphones(&mut self) {
        let chosen = self.chosen_microphone();
        if let Some(devices) = &self.devices {
            self.platform.show_microphones(devices, chosen.as_ref());
        }
    }

    fn set_microphone_notice(&mut self, notice: Option<String>) {
        if let Some(open) = &mut self.open
            && open.microphone_notice != notice
        {
            open.microphone_notice = notice;
            self.render();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Call, Rig};
    use super::*;
    use crate::dictation::Event;
    use crate::services::FailureKind;

    fn device(id: &str) -> Device {
        Device {
            id: id.into(),
            name: format!("Mic {id}"),
        }
    }

    fn connected(ids: &[&str]) -> Devices {
        Devices {
            all: ids.iter().map(|id| device(id)).collect(),
            default: Some("Built-in".into()),
        }
    }

    fn choose(rig: &mut Rig, id: Option<&str>) {
        rig.controller
            .microphone_menu(MenuEvent::Chosen(id.map(device)));
    }

    fn switched(rig: &mut Rig, id: Option<&str>, result: Result<(), Failure>) {
        let session = Session(rig.controller.sessions);
        rig.controller
            .microphone_switched(session, id.map(device), result);
    }

    fn broken() -> Failure {
        Failure {
            kind: FailureKind::NoMicrophone,
            message: "It broke.".into(),
        }
    }

    /// The microphones switched to since this was last asked.
    fn switches(rig: &mut Rig) -> Vec<Option<Device>> {
        rig.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::SwitchMicrophone(device) => Some(device),
                _ => None,
            })
            .collect()
    }

    fn chosen(rig: &Rig) -> Option<Device> {
        rig.controller.chosen_microphone()
    }

    #[test]
    fn choosing_while_listening_switches_and_is_stored() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.calls();

        choose(&mut rig, Some("a"));

        let calls = rig.calls();
        assert!(calls.contains(&Call::SwitchMicrophone(Some(device("a")))));
        assert!(calls.iter().any(
            |call| matches!(call, Call::StoreSettings(s) if s.microphone == Some(device("a")))
        ));
        assert!(!calls.contains(&Call::StopSpeech));
    }

    #[test]
    fn a_dictation_starts_with_the_chosen_microphone() {
        let mut rig = Rig::idle();
        choose(&mut rig, Some("a"));
        rig.open();
        rig.key();
        assert_eq!(rig.controller.platform.started_with, [Some(device("a"))]);
    }

    #[test]
    fn choosing_once_finished_waits_for_the_next_dictation() {
        let mut rig = Rig::finished("hello");
        choose(&mut rig, Some("a"));
        assert_eq!(switches(&mut rig), []);
        assert_eq!(chosen(&rig), Some(device("a")));
    }

    #[test]
    fn choosing_while_finishing_does_not_turn_a_microphone_on() {
        let mut rig = Rig::listening();
        rig.say("hello");
        rig.popup(Event::Enter { repeat: false });
        choose(&mut rig, Some("a"));
        assert_eq!(switches(&mut rig), []);
    }

    #[test]
    fn choosing_while_the_microphone_opens_switches_once_it_is_open() {
        let mut rig = Rig::idle();
        rig.open();
        rig.key();
        choose(&mut rig, Some("a"));
        assert_eq!(switches(&mut rig), []);

        rig.started();

        assert_eq!(switches(&mut rig), [Some(device("a"))]);
    }

    #[test]
    fn a_microphone_that_does_not_start_brings_back_the_previous_choice() {
        let mut rig = Rig::listening();
        choose(&mut rig, Some("a"));
        switched(&mut rig, Some("a"), Ok(()));
        choose(&mut rig, Some("b"));

        switched(&mut rig, Some("b"), Err(broken()));

        assert_eq!(chosen(&rig), Some(device("a")));
        assert!(
            rig.notice_text()
                .contains("previous microphone is still in use")
        );
        choose(&mut rig, None);
        assert_eq!(rig.notice_text(), "");
    }

    #[test]
    fn a_late_failure_does_not_undo_a_newer_choice() {
        let mut rig = Rig::listening();
        choose(&mut rig, Some("a"));
        choose(&mut rig, Some("b"));
        switched(&mut rig, Some("a"), Err(broken()));
        assert_eq!(chosen(&rig), Some(device("b")));
        assert_eq!(rig.notice_text(), "");
    }

    #[test]
    fn a_missing_microphone_is_mentioned_and_used_again_once_connected() {
        let mut rig = Rig::listening();
        choose(&mut rig, Some("a"));
        rig.calls();

        rig.controller.microphones_loaded(connected(&["b"]));
        assert_eq!(
            rig.notice_text(),
            "Mic a is not connected, so the system default is used."
        );
        assert_eq!(chosen(&rig), Some(device("a")));
        assert_eq!(switches(&mut rig), []);

        rig.controller.microphones_loaded(connected(&["a", "b"]));
        assert_eq!(rig.notice_text(), "");
        assert_eq!(switches(&mut rig), [Some(device("a"))]);
    }

    #[test]
    fn microphones_are_looked_up_when_a_dictation_or_the_menu_opens() {
        let mut rig = Rig::idle();
        let before = rig.controller.platform.microphone_loads;
        rig.open();
        rig.controller.microphone_menu(MenuEvent::Opened);
        assert_eq!(rig.controller.platform.microphone_loads, before + 2);
    }
}
