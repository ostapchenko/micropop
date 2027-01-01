//! The field for the model, which searches the models while the owner types.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSComboBox, NSComboBoxDelegate, NSControl, NSControlTextEditingDelegate, NSEvent, NSTextField,
    NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol, NSRect, NSString};

use crate::settings_model::{ModelList, ModelsView, Provider, best, found, matching};
use crate::ui::components::label::Label;
use crate::ui::components::name;
use crate::ui::components::suggestions::Suggestions;

/// The part at the right end of a combo box that is its button.
const BUTTON_WIDTH: f64 = 24.0;
/// Said while a search finds nothing.
const NO_MATCH: &str = "No model matches. Press Return to use this name anyway.";

define_class!(
    // SAFETY: NSComboBox puts no requirements on subclasses that only handle a click, and Combo
    // does not implement Drop.
    #[unsafe(super(NSComboBox))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    /// A combo box whose button does something else than open the list of its own. That one
    /// stops everything else while it is open, and so can't follow what is typed.
    struct Combo;

    impl Combo {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if point.x < self.bounds().size.width - BUTTON_WIDTH {
                // SAFETY: the superclass implements this method with this signature.
                let () = unsafe { msg_send![super(self), mouseDown: event] };
            } else if self.isEnabled() {
                (self.ivars())();
            }
        }
    }
);

impl Combo {
    fn new(mtm: MainThreadMarker, on_button: impl Fn() + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Box::new(on_button));
        // SAFETY: this is NSComboBox's designated initialiser with the argument it takes.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

pub(super) struct Ivars {
    /// For searching the models.
    combo: Retained<Combo>,
    /// In place of the combo box while there is nothing to search.
    plain: Retained<NSTextField>,
    hint: Label,
    /// What the hint says unless a search finds nothing.
    advice: RefCell<String>,
    suggestions: Retained<Suggestions>,
    /// Every model there is to pick from.
    models: RefCell<Vec<String>>,
    /// Whose they are.
    provider: Cell<Option<Provider>>,
    /// The model in use.
    chosen: RefCell<String>,
    /// Whether the owner has typed something that is not a choice yet.
    typing: Cell<bool>,
    /// Takes the ID of the chosen model.
    on_choice: Box<dyn Fn(String)>,
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and ModelField does not implement
    // Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    /// The field. Only what was chosen is reported, never half a name.
    pub(super) struct ModelField;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for ModelField {}

    // SAFETY: the method signatures match those of NSControlTextEditingDelegate.
    unsafe impl NSControlTextEditingDelegate for ModelField {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _notification: &NSNotification) {
            self.ivars().typing.set(true);
            self.search();
        }

        #[unsafe(method(controlTextDidEndEditing:))]
        fn editing_ended(&self, _notification: &NSNotification) {
            self.ivars().suggestions.close();
            self.finish();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _control: &NSControl, _text: &NSTextView, command: Sel) -> bool {
            self.key(command)
        }
    }

    // SAFETY: NSTextFieldDelegate has only optional methods, and none is implemented.
    unsafe impl NSTextFieldDelegate for ModelField {}

    // SAFETY: the method signature matches that of NSComboBoxDelegate.
    unsafe impl NSComboBoxDelegate for ModelField {
        // `VoiceOver` can still use the combo box's own list.
        #[unsafe(method(comboBoxSelectionDidChange:))]
        fn own_list_used(&self, _notification: &NSNotification) {
            let place = usize::try_from(self.ivars().combo.indexOfSelectedItem()).ok();
            let model = place.and_then(|place| self.ivars().models.borrow().get(place).cloned());
            if let Some(model) = model {
                self.choose(model);
            }
        }
    }
);

impl ModelField {
    /// The field, which says in `hint` if a search finds nothing.
    pub(super) fn new(
        mtm: MainThreadMarker,
        hint: Label,
        on_choice: impl Fn(String) + 'static,
    ) -> Retained<Self> {
        // Known only once everything inside is there.
        let known = Rc::new(RefCell::new(Weak::<Self>::default()));
        let on_pick = {
            let known = Rc::clone(&known);
            move |place| {
                if let Some(this) = known.borrow().load() {
                    this.pick(place);
                }
            }
        };
        let on_button = {
            let known = Rc::clone(&known);
            move || {
                if let Some(this) = known.borrow().load() {
                    this.toggle();
                }
            }
        };
        let combo = Combo::new(mtm, on_button);
        let plain = NSTextField::new(mtm);
        for field in [&*combo as &NSView, &plain] {
            name(field, "Model");
        }
        let this = Self::alloc(mtm).set_ivars(Ivars {
            combo: combo.clone(),
            plain: plain.clone(),
            hint,
            advice: RefCell::default(),
            suggestions: Suggestions::new(mtm, on_pick),
            models: RefCell::default(),
            provider: Cell::new(None),
            chosen: RefCell::default(),
            typing: Cell::new(false),
            on_choice: Box::new(on_choice),
        });
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        known.replace(Weak::from_retained(&this));
        // SAFETY: the field holds its delegate weakly, and the delegate keeps the field.
        unsafe { NSComboBox::setDelegate(&combo, Some(ProtocolObject::from_ref(&*this))) };
        // SAFETY: as above.
        unsafe { plain.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
        this
    }

    /// The views to put in a layout, one of which is visible.
    pub(super) fn views(&self) -> [&NSView; 2] {
        [&self.ivars().combo, &self.ivars().plain]
    }

    /// Shows the model and what there is to pick from. What is being typed stays.
    pub(super) fn render(&self, shown: &ModelsView, can_change: bool) {
        let ivars = self.ivars();
        let models = match &shown.list {
            ModelList::Ready(models) => models.as_slice(),
            ModelList::NeedsKey | ModelList::Loading | ModelList::Unavailable => &[],
        };
        // A list is offered only with something in it. Without one, a name can be typed.
        let only_typed = shown.list == ModelList::Unavailable;
        ivars.combo.setHidden(only_typed);
        ivars.plain.setHidden(!only_typed);
        ivars.combo.setEnabled(can_change && !models.is_empty());
        ivars.plain.setEnabled(can_change);

        if *ivars.models.borrow() != models || ivars.provider.get() != Some(shown.provider) {
            ivars.models.replace(models.to_vec());
            ivars.provider.set(Some(shown.provider));
            ivars.typing.set(false);
            ivars.suggestions.close();
            ivars.combo.removeAllItems();
            for id in models {
                // SAFETY: the combo box takes any object that it can show, such as a string.
                unsafe { ivars.combo.addItemWithObjectValue(&NSString::from_str(id)) };
            }
        }
        ivars.chosen.replace(shown.model.clone());
        ivars.advice.replace(shown.hint.clone());
        if ivars.typing.get() {
            return;
        }
        for field in [&ivars.combo as &NSTextField, &ivars.plain] {
            if field.stringValue().to_string() != shown.model {
                field.setStringValue(&NSString::from_str(&shown.model));
            }
            field.setPlaceholderString(Some(&NSString::from_str(&shown.placeholder)));
        }
        ivars.hint.set_or_hide(&shown.hint);
    }

    /// What is in the visible field.
    fn typed(&self) -> String {
        let ivars = self.ivars();
        let field: &NSTextField = if ivars.plain.isHidden() {
            &ivars.combo
        } else {
            &ivars.plain
        };
        field.stringValue().to_string()
    }

    /// Lists the models that match what is typed.
    fn search(&self) {
        let ivars = self.ivars();
        let (models, typed) = (ivars.models.borrow(), self.typed());
        if models.is_empty() {
            return;
        }
        let matches = matching(&models, &typed);
        if matches.is_empty() {
            ivars.hint.set_or_hide(NO_MATCH);
            ivars.suggestions.close();
        } else {
            ivars.hint.set_or_hide(&ivars.advice.borrow());
            self.open(&matches, best(&matches, &typed));
        }
    }

    /// Lists every model, whatever is in the field.
    fn show_all(&self) {
        let ivars = self.ivars();
        let models = ivars.models.borrow();
        let chosen = ivars.chosen.borrow();
        let place = models.iter().position(|model| *model == *chosen);
        self.open(&models.iter().collect::<Vec<_>>(), place);
    }

    fn open(&self, models: &[&String], highlighted: Option<usize>) {
        let combo = &self.ivars().combo;
        let items = models.iter().map(|model| (*model).clone()).collect();
        let field = Weak::from_retained(combo);
        let suggestions = &self.ivars().suggestions;
        suggestions.open(combo, items, highlighted, move || {
            // Ends editing, which also closes the list.
            if let Some(window) = field.load().and_then(|field| field.window()) {
                window.makeFirstResponder(None);
            }
        });
    }

    fn toggle(&self) {
        let ivars = self.ivars();
        if ivars.suggestions.is_open() {
            return ivars.suggestions.close();
        }
        if ivars.combo.currentEditor().is_none()
            && let Some(window) = ivars.combo.window()
        {
            window.makeFirstResponder(Some(&ivars.combo));
        }
        self.show_all();
    }

    /// Acts on a key that is for the list, and says whether it did.
    fn key(&self, command: Sel) -> bool {
        let ivars = self.ivars();
        let list = &ivars.suggestions;
        let is_open = list.is_open();
        if command == sel!(moveDown:) && !ivars.models.borrow().is_empty() {
            if is_open {
                list.step(true);
            } else {
                self.show_all();
            }
        } else if command == sel!(moveUp:) && is_open {
            list.step(false);
        } else if command == sel!(insertNewline:) && (is_open || ivars.typing.get()) {
            if let Some(place) = list.highlighted().filter(|_| is_open) {
                self.pick(place);
            } else {
                list.close();
                self.finish();
            }
        } else if command == sel!(cancelOperation:) && (is_open || ivars.typing.get()) {
            list.close();
            // The same model again brings its name back.
            let chosen = ivars.chosen.borrow().clone();
            self.choose(chosen);
        } else {
            return false;
        }
        true
    }

    fn pick(&self, place: usize) {
        let list = &self.ivars().suggestions;
        if let Some(model) = list.item(place) {
            list.close();
            self.choose(model);
        }
    }

    /// Makes a model of what was typed, if anything was.
    fn finish(&self) {
        let ivars = self.ivars();
        if ivars.typing.get() {
            let model = found(
                &ivars.models.borrow(),
                &self.typed(),
                &ivars.chosen.borrow(),
            );
            self.choose(model);
        }
    }

    fn choose(&self, model: String) {
        self.ivars().typing.set(false);
        (self.ivars().on_choice)(model);
    }
}
