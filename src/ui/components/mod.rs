//! What windows and pop-ups are made of. Each part wraps the controls of `AppKit` that it needs,
//! so that a feature only says what to show and what to do.

use objc2_app_kit::{NSAccessibility, NSView};
use objc2_foundation::NSString;

pub(super) mod button;
pub(super) mod card;
pub(super) mod color;
pub(super) mod field;
pub(super) mod icon;
pub(super) mod label;
pub(super) mod layout;
pub(super) mod logo;
pub(super) mod motion;
pub(super) mod notice;
pub(super) mod panel;
pub(super) mod pick_list;
pub(super) mod picker;
pub(super) mod rich_text;
pub(super) mod sortable;
pub(super) mod spinner;
pub(super) mod suggestions;
pub(super) mod switch;
pub(super) mod tabs;
mod target;
pub(super) mod text_box;
pub(super) mod tip;
pub(super) mod voice_bar;
pub(super) mod waiting;
mod waveform;

/// What `VoiceOver` calls a view.
pub(super) fn name(view: &NSView, label: &str) {
    view.setAccessibilityLabel(Some(&NSString::from_str(label)));
}
