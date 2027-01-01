//! The page about the app as a whole.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::controls::{ActionButton, Send, menu, switch};
use super::permission_row::PermissionRow;
use crate::settings_model::{
    Action, GeneralAction, KEEP_CHOICES, LoginAction, Permission, SettingsModel, THEMES,
};
use crate::ui::components::button::Face;
use crate::ui::components::card::{
    CARD_WIDTH, Card, actions, entry, hint, notice, page, row, section,
};
use crate::ui::components::label::Label;
use crate::ui::components::notice::NoticeView;
use crate::ui::components::picker::Picker;
use crate::ui::components::switch::Switch;

/// The controls for opening Micropop, for its looks, sounds and permissions, and for how long History is kept.
pub(super) struct GeneralPage {
    view: Retained<NSStackView>,
    login: Switch,
    login_notice: NoticeView,
    system_settings: ActionButton,
    /// The row with this button.
    help: Retained<NSStackView>,
    theme: Picker<Action>,
    sounds: Switch,
    permissions: [PermissionRow; 2],
    keep: Picker<Action>,
    question: NoticeView,
    confirm: ActionButton,
    cancel: ActionButton,
    /// The row with these buttons.
    answers: Retained<NSStackView>,
}

impl GeneralPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let login = switch(mtm, send, "Open at login", |on| {
            Action::Login(LoginAction::Turn(on))
        });
        let login_notice = notice(mtm);
        let system_settings = ActionButton::push(mtm, send);
        let sounds = switch(mtm, send, "Play sounds", |on| {
            Action::General(GeneralAction::PlaySounds(on))
        });
        let theme = menu(mtm, send, "Theme");
        let keep = menu(mtm, send, "Keep history");
        let question = notice(mtm);
        let [confirm, cancel] = [(); 2].map(|()| ActionButton::push(mtm, send));
        let answers = actions(mtm, CARD_WIDTH, &[cancel.view(), confirm.view()]);
        let help = actions(mtm, CARD_WIDTH, &[system_settings.view()]);

        let opening = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &login.entry(mtm),
                        login_notice.view(),
                        &help,
                        hint(
                            mtm,
                            "Micropop waits in the menu bar, ready for its shortcuts. It does \
                             not start listening by itself.",
                        )
                        .view(),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &sounds.entry(mtm),
                        hint(mtm, "A soft sound when listening starts and when it stops.").view(),
                    ],
                ),
            ],
        );
        let looks = Card::new(
            mtm,
            &[&row(
                mtm,
                &[&entry(
                    mtm,
                    Label::new(mtm, "Theme").view(),
                    &[theme.view()],
                )],
            )],
        );
        let permissions = permission_rows(mtm, send);
        let allowed = Card::new(mtm, &permissions.each_ref().map(PermissionRow::view));
        let history = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &entry(mtm, Label::new(mtm, "Keep history").view(), &[keep.view()]),
                    question.view(),
                    &answers,
                    hint(
                        mtm,
                        "Applies to dictations, prompts and translations. Older ones are \
                         deleted; a prompt's time starts again with each message.",
                    )
                    .view(),
                ],
            )],
        );
        let view = page(
            mtm,
            &[
                Label::title(mtm, "General").view(),
                &section(mtm, "", opening.view(), ""),
                &section(mtm, "Appearance", looks.view(), ""),
                &section(mtm, "Permissions", allowed.view(), ""),
                &section(mtm, "History", history.view(), ""),
            ],
        );
        Self {
            view,
            login,
            login_notice,
            system_settings,
            help,
            theme,
            sounds,
            permissions,
            keep,
            question,
            confirm,
            cancel,
            answers,
        }
    }
}

fn permission_rows(mtm: MainThreadMarker, send: &Send) -> [PermissionRow; 2] {
    [
        PermissionRow::new(
            mtm,
            send,
            Permission::Microphone,
            "Microphone",
            "Lets Micropop hear you, only while it listens.",
        ),
        PermissionRow::new(
            mtm,
            send,
            Permission::Accessibility,
            "Accessibility",
            "Lets Micropop type text into the app you came from.",
        ),
    ]
}

impl Page for GeneralPage {
    fn view(&self) -> &NSView {
        &self.view
    }

    fn render(&self, model: &SettingsModel) {
        let login = model.login();
        self.login.set(login.on, login.can_change);
        self.login_notice.set(login.notice.as_ref());
        self.help.setHidden(!login.blocked);
        let open = Action::Login(LoginAction::OpenSystemSettings);
        self.system_settings.set(
            login
                .blocked
                .then_some((Face::new("Open Login Items…", "gearshape"), open)),
        );

        for row in &self.permissions {
            row.render(model);
        }

        let general = model.general();
        let can_change = model.can_change();
        self.theme.offer(
            THEMES
                .iter()
                .map(|(theme, title)| {
                    (
                        title.to_string(),
                        Action::General(GeneralAction::Theme(*theme)),
                    )
                })
                .collect(),
        );
        self.theme.select(general.theme);
        self.theme.view().setEnabled(can_change);
        self.sounds.set(general.plays_sounds, can_change);
        self.keep.offer(
            KEEP_CHOICES
                .iter()
                .map(|(days, title)| {
                    (
                        title.to_string(),
                        Action::General(GeneralAction::Keep(*days)),
                    )
                })
                .collect(),
        );
        self.keep.select(general.keep);
        self.keep.view().setEnabled(can_change);
        self.question.set(general.question.as_ref());
        let asks = general.question.is_some();
        self.answers.setHidden(!asks);
        let answer = |face, action| asks.then_some((face, Action::General(action)));
        self.confirm.set(answer(
            Face::danger("Delete Older", "trash"),
            GeneralAction::ConfirmKeep,
        ));
        self.cancel.set(answer(
            Face::new("Cancel", "xmark"),
            GeneralAction::CancelKeep,
        ));
    }
}
