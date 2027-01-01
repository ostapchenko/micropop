//! A menu that shows which of several values is chosen.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSControlSize, NSFont, NSLayoutConstraintOrientation, NSLineBreakMode, NSMenuItem,
    NSPopUpButton, NSPopUpButtonWillPopUpNotification,
};
use objc2_foundation::{NSInteger, NSRect, NSString};

use super::icon::symbol;
use super::name;
use super::target::Target;

/// Each value with its title.
type Items<T> = Vec<(String, T)>;

/// Marks what is in the menu but no value.
const NO_VALUE: NSInteger = -1;

/// The menu. It offers nothing until [`offer`](Self::offer).
pub(in crate::ui) struct Picker<T> {
    view: Retained<NSPopUpButton>,
    items: Rc<RefCell<Items<T>>>,
    /// What a menu always shows that is not about what is chosen.
    title: Option<&'static str>,
    /// Whether the first value is apart from the others.
    first_apart: bool,
    targets: Vec<Retained<Target>>,
}

impl<T: Clone + PartialEq + 'static> Picker<T> {
    /// A menu that `VoiceOver` calls `label` and that passes on what is chosen.
    pub(in crate::ui) fn new(
        mtm: MainThreadMarker,
        label: &str,
        on_choice: impl Fn(T) + 'static,
    ) -> Self {
        Self::of(mtm, label, None, on_choice)
    }

    /// A menu to add something, which always shows `title`.
    pub(in crate::ui) fn adding(
        mtm: MainThreadMarker,
        label: &str,
        title: &'static str,
        on_choice: impl Fn(T) + 'static,
    ) -> Self {
        let picker = Self::of(mtm, label, Some(title), on_choice);
        picker.fill(&[]);
        picker
    }

    fn of(
        mtm: MainThreadMarker,
        label: &str,
        title: Option<&'static str>,
        on_choice: impl Fn(T) + 'static,
    ) -> Self {
        let view = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            NSRect::ZERO,
            title.is_some(),
        );
        name(&view, label);
        let items = Rc::new(RefCell::new(Items::new()));
        let target = Target::of(mtm, &view, {
            // The target belongs to this value, not to the view, so nothing refers in a circle.
            let (view, items) = (view.clone(), Rc::clone(&items));
            move || {
                let item = view.selectedItem();
                let place = item.and_then(|item| usize::try_from(item.tag()).ok());
                let chosen = place.and_then(|place| {
                    items
                        .borrow()
                        .get(place)
                        .map(|(_, value): &(_, T)| value.clone())
                });
                if let Some(value) = chosen {
                    on_choice(value);
                }
            }
        });
        Self {
            view,
            items,
            title,
            first_apart: false,
            targets: vec![target],
        }
    }

    /// The same, but small.
    pub(in crate::ui) fn small(self) -> Self {
        self.view.setControlSize(NSControlSize::Small);
        self.view.setFont(Some(&NSFont::systemFontOfSize(
            NSFont::smallSystemFontSize(),
        )));
        self
    }

    /// The same without a border.
    pub(in crate::ui) fn plain(self) -> Self {
        self.view.setBordered(false);
        self
    }

    /// The same with a line below the first value.
    pub(in crate::ui) fn first_apart(mut self) -> Self {
        self.first_apart = true;
        self
    }

    /// The same, never wider than this, and the first to give way to what is beside it.
    pub(in crate::ui) fn at_most(self, width: f64) -> Self {
        /// Below that of every text.
        const SHRINKS: f32 = 490.0;
        self.view
            .setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        self.view
            .setContentCompressionResistancePriority_forOrientation(
                SHRINKS,
                NSLayoutConstraintOrientation::Horizontal,
            );
        self.view
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(width)
            .setActive(true);
        self
    }

    /// The same, which also says when it opens.
    pub(in crate::ui) fn on_open(
        mut self,
        mtm: MainThreadMarker,
        opens: impl Fn() + 'static,
    ) -> Self {
        // SAFETY: the constant is an immutable string that AppKit provides.
        let will_open = unsafe { NSPopUpButtonWillPopUpNotification };
        self.targets
            .push(Target::of_notification(mtm, will_open, &self.view, opens));
        self
    }

    /// Offers these values.
    pub(in crate::ui) fn offer(&self, items: Items<T>) {
        // An open menu is left alone unless something changed.
        if *self.items.borrow() != items {
            self.fill(&items);
            self.items.replace(items);
        }
    }

    /// Offers these values and shows the chosen one.
    pub(in crate::ui) fn set(&self, items: Items<T>, chosen: &T) {
        let place = items.iter().position(|(_, value)| value == chosen);
        self.offer(items);
        self.select(place);
    }

    /// Shows the value at this place as chosen, or none.
    pub(in crate::ui) fn select(&self, place: Option<usize>) {
        match place.and_then(|place| NSInteger::try_from(place).ok()) {
            Some(place) => {
                self.view.selectItemWithTag(place);
            }
            None => self.view.selectItemAtIndex(-1),
        }
    }

    fn fill(&self, items: &[(String, T)]) {
        let mtm = self.view.mtm();
        let Some(menu) = self.view.menu() else { return };
        menu.removeAllItems();
        // Added to the menu itself: the button would drop an equal name.
        let add = |title: &str, tag| {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            item.setTag(tag);
            menu.addItem(&item);
            item
        };
        if let Some(title) = self.title {
            // Such a menu shows its first entry as the title.
            add(title, NO_VALUE).setImage(symbol("plus", "").as_deref());
        }
        for (tag, (title, _)) in (0..).zip(items) {
            add(title, tag);
            if self.first_apart && tag == 0 && items.len() > 1 {
                let separator = NSMenuItem::separatorItem(mtm);
                separator.setTag(NO_VALUE);
                menu.addItem(&separator);
            }
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSPopUpButton {
        &self.view
    }
}
