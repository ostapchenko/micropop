//! Which microphones there are, and which one the owner has chosen.

use serde::{Deserialize, Serialize};

/// A microphone that can be chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// What macOS knows it by, also after it was disconnected.
    pub id: String,
    /// What macOS calls it.
    pub name: String,
}

/// The microphones that are connected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// Every one of them.
    pub all: Vec<Device>,
    /// The name of the system default, if there is one.
    pub default: Option<String>,
}

/// An entry of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What the menu shows.
    pub title: String,
    /// The microphone; `None` follows the system default.
    pub device: Option<Device>,
}

/// What the owner did with the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEvent {
    /// It opens, so it should be up to date.
    Opened,
    /// This was chosen; `None` follows the system default.
    Chosen(Option<Device>),
}

impl Devices {
    /// Whether this microphone is connected.
    #[must_use]
    pub fn has(&self, device: &Device) -> bool {
        self.all.iter().any(|known| known.id == device.id)
    }

    /// The menu's entries, the system default first.
    #[must_use]
    pub fn choices(&self) -> Vec<Choice> {
        let title = self.default.as_ref().map_or_else(
            || "System default".into(),
            |name| format!("System default ({name})"),
        );
        let default = Choice {
            title,
            device: None,
        };
        let devices = self.all.iter().map(|device| Choice {
            title: device.name.clone(),
            device: Some(device.clone()),
        });
        std::iter::once(default).chain(devices).collect()
    }

    /// The place among [`choices`](Self::choices) of the one in use: the system default stands
    /// in for a microphone that is not connected.
    #[must_use]
    pub fn selected(&self, chosen: Option<&Device>) -> usize {
        chosen
            .and_then(|chosen| self.all.iter().position(|device| device.id == chosen.id))
            .map_or(0, |index| index + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
        }
    }

    fn two() -> Devices {
        Devices {
            all: vec![device("1", "Same"), device("2", "Same")],
            default: Some("Built-in".into()),
        }
    }

    #[test]
    fn the_system_default_comes_first_and_names_its_microphone() {
        let titles: Vec<_> = two().choices().into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["System default (Built-in)", "Same", "Same"]);
        assert_eq!(Devices::default().choices()[0].title, "System default");
    }

    #[test]
    fn the_chosen_one_is_selected_by_id_or_else_the_system_default() {
        assert_eq!(two().selected(Some(&device("2", "Renamed"))), 2);
        assert_eq!(two().selected(Some(&device("3", "Same"))), 0);
        assert_eq!(two().selected(None), 0);
    }
}
