//! The page that says what Micropop is, which version this is and where it comes from.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSLayoutAttribute, NSStackView, NSView};

use super::Page;
use crate::config;
use crate::settings_model::SettingsModel;
use crate::ui::components::card::{CARD_WIDTH, on_card, page};
use crate::ui::components::label::Label;
use crate::ui::components::layout::{around, column, set_width};
use crate::ui::components::logo;

const ICON: f64 = 80.0;
const MARGIN: f64 = 24.0;

const PURPOSE: &str = "A tiny helper that pops up over any app, then gets out of your way.";
const FEATURES: &str = "Speak, write and ask with AI, right where you work.";

/// The page, on which nothing ever changes.
pub(super) struct AboutPage {
    view: Retained<NSStackView>,
}

impl AboutPage {
    pub(super) fn new(mtm: MainThreadMarker) -> Self {
        let icon = logo::app_icon(mtm, ICON);
        let name = Label::title(mtm, "Micropop");
        let version = Label::small(mtm);
        version.set(concat!("Version ", env!("CARGO_PKG_VERSION")));
        // To report it.
        version.view().setSelectable(true);
        let words = [PURPOSE, FEATURES].map(|words| Label::wrapping(mtm, words).centered());
        let website = Label::link(mtm, config::app::WEBSITE);
        for wrapping in [&words[0], &words[1], &website] {
            set_width(wrapping.view(), CARD_WIDTH);
        }

        let rows = column(
            mtm,
            &[
                &icon,
                name.view(),
                version.view(),
                words[0].view(),
                words[1].view(),
                website.view(),
            ],
        );
        rows.setAlignment(NSLayoutAttribute::CenterX);
        rows.setSpacing(12.0);
        // The name and its version belong together, and so do the two sentences.
        rows.setCustomSpacing_afterView(2.0, name.view());
        rows.setCustomSpacing_afterView(4.0, words[0].view());
        rows.setEdgeInsets(around(MARGIN));
        let view = page(
            mtm,
            &[Label::title(mtm, "About").view(), &on_card(mtm, &rows)],
        );
        Self { view }
    }
}

impl Page for AboutPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, _model: &SettingsModel) {}
}
