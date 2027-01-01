//! The menu of the status item, with real `AppKit` objects.

#[allow(
    dead_code,
    unused_imports,
    reason = "a menu has no window, which most of this is for"
)]
mod support;

use std::cell::Cell;

use micropop::prompts::{self, Prompt};
use micropop::shortcuts::{DICTATION, parse};
use micropop::ui::menu_bar::{Command, StatusMenu};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSMenuItem;
use support::run_checks;

thread_local! {
    static CHOSEN: Cell<Option<Command>> = const { Cell::new(None) };
}

fn menu(mtm: MainThreadMarker, prompts: &[Prompt]) -> StatusMenu {
    let menu = StatusMenu::new(mtm, |command| CHOSEN.set(Some(command)));
    menu.show_prompts(prompts);
    menu
}

fn items(menu: &StatusMenu) -> Vec<Retained<NSMenuItem>> {
    let items = menu.view().itemArray();
    items.iter().filter(|item| !item.isHidden()).collect()
}

/// The titles from top to bottom, with a dash for a line.
fn titles(menu: &StatusMenu) -> Vec<String> {
    let title = |item: &Retained<NSMenuItem>| {
        if item.isSeparatorItem() {
            "-".to_owned()
        } else {
            item.title().to_string()
        }
    };
    items(menu).iter().map(title).collect()
}

fn the_prompts_are_listed_between_the_features_and_the_rest(mtm: MainThreadMarker) {
    let menu = menu(mtm, &prompts::ready_made());
    let expected = [
        "Dictate",
        "Translate",
        "-",
        "Prompts",
        "Refine message",
        "Quick question",
        "-",
        "History",
        "Settings…",
        "-",
        "About Micropop",
        "Quit Micropop",
    ];
    assert_eq!(titles(&menu), expected);
}

fn without_prompts_their_heading_and_line_are_gone(mtm: MainThreadMarker) {
    let menu = menu(mtm, &prompts::ready_made());
    menu.show_prompts(&[]);
    let shown = titles(&menu);
    assert_eq!(shown[..4], ["Dictate", "Translate", "-", "History"]);
    menu.show_prompts(&prompts::ready_made()[1..]);
    assert_eq!(titles(&menu)[2..5], ["-", "Prompts", "Quick question"]);
}

fn choosing_a_prompt_tells_its_place(mtm: MainThreadMarker) {
    let menu = menu(mtm, &prompts::ready_made());
    let title = objc2_foundation::NSString::from_str("Quick question");
    let place = menu.view().indexOfItemWithTitle(&title);
    menu.view().performActionForItemAtIndex(place);
    assert_eq!(CHOSEN.take(), Some(Command::Prompt(1)));
}

fn shortcuts_are_shown_beside_what_they_open(mtm: MainThreadMarker) {
    let menu = menu(mtm, &prompts::ready_made());
    menu.show_shortcut(DICTATION, &parse("ctrl+shift+KeyM").unwrap());
    let keys = items(&menu)
        .iter()
        .map(|item| item.keyEquivalent().to_string())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["m", "", "", "", "e", "q", "", "h", ",", "", "", "q"]);
}

run_checks![
    the_prompts_are_listed_between_the_features_and_the_rest,
    without_prompts_their_heading_and_line_are_gone,
    choosing_a_prompt_tells_its_place,
    shortcuts_are_shown_beside_what_they_open,
];
