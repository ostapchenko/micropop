//! The dictation pop-up's menu of languages.

use objc2::MainThreadMarker;
use objc2_app_kit::NSView;

use super::components::picker::Picker;
use crate::services::Switcher;

/// Hidden unless there is something to switch between.
pub(super) struct LanguageMenu(Picker<&'static str>);

impl LanguageMenu {
    /// A menu that passes on the value of the chosen language.
    pub(super) fn new(mtm: MainThreadMarker, on_choice: impl Fn(&'static str) + 'static) -> Self {
        let picker = Picker::new(mtm, "Language", on_choice).small();
        picker.view().setHidden(true);
        Self(picker)
    }

    /// Offers these languages and shows the one in use, or hides the menu.
    pub(super) fn set(&self, languages: Option<&Switcher>) {
        self.view().setHidden(languages.is_none());
        if let Some(languages) = languages {
            let choices = languages.choices.iter();
            let items = choices.map(|choice| (choice.label.to_owned(), choice.value));
            self.0.set(items.collect(), &languages.active.value);
        }
    }

    /// The view to put in a layout.
    pub(super) fn view(&self) -> &NSView {
        self.0.view()
    }
}
