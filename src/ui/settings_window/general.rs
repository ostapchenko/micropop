//! The page about the app as a whole.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSStackView, NSView};

use super::Page;
use super::form::{Card, entry, hint, label, notice, page, row, section, title};
use super::permission_row::PermissionRow;
use super::switch::Switch;
use crate::settings_model::{
    Action, GeneralAction, KEEP_CHOICES, LoginAction, Permission, SettingsModel, THEMES,
};
use crate::ui::notice::NoticeView;
use crate::ui::settings_controls::{ActionButton, PopUp, Send};
use crate::ui::{line, name};

/// The controls for opening Micropop, for its looks, sounds and permissions, and for how long History is kept.
pub(super) struct GeneralPage {
    view: Retained<NSStackView>,
    login: Switch,
    login_notice: NoticeView,
    system_settings: ActionButton,
    theme: PopUp,
    sounds: Switch,
    permissions: [PermissionRow; 2],
    keep: PopUp,
    question: NoticeView,
    confirm: ActionButton,
    cancel: ActionButton,
    /// The row with these buttons.
    answers: Retained<NSStackView>,
}

impl GeneralPage {
    pub(super) fn new(mtm: MainThreadMarker, send: &Send) -> Self {
        let login = Switch::new(mtm, send, "Open at login", |on| {
            Action::Login(LoginAction::Turn(on))
        });
        let login_notice = notice(mtm);
        let system_settings = ActionButton::push(mtm, send);
        let sounds = Switch::new(mtm, send, "Play sounds", |on| {
            Action::General(GeneralAction::PlaySounds(on))
        });
        let theme = PopUp::choice(mtm, send);
        name(theme.view(), "Theme");
        let keep = PopUp::choice(mtm, send);
        name(keep.view(), "Keep history");
        let question = notice(mtm);
        let [confirm, cancel] = [(); 2].map(|()| ActionButton::push(mtm, send));
        let answers = line(mtm, &[confirm.view(), cancel.view()]);

        let opening = Card::new(
            mtm,
            &[
                &row(
                    mtm,
                    &[
                        &login.entry(mtm),
                        login_notice.view(),
                        system_settings.view(),
                        &hint(
                            mtm,
                            "Micropop waits in the menu bar, ready for its shortcuts. It does \
                             not start listening by itself.",
                        ),
                    ],
                ),
                &row(
                    mtm,
                    &[
                        &sounds.entry(mtm),
                        &hint(mtm, "A soft sound when listening starts and when it stops."),
                    ],
                ),
            ],
        );
        let looks = Card::new(
            mtm,
            &[&row(
                mtm,
                &[&entry(mtm, &label(mtm, "Theme"), &[theme.view()])],
            )],
        );
        let permissions = permission_rows(mtm, send);
        let allowed = Card::new(mtm, &permissions.each_ref().map(PermissionRow::view));
        let history = Card::new(
            mtm,
            &[&row(
                mtm,
                &[
                    &entry(mtm, &label(mtm, "Keep history"), &[keep.view()]),
                    question.view(),
                    &answers,
                    &hint(
                        mtm,
                        "Applies to dictations, prompts and translations. Older ones are \
                         deleted; a prompt's time starts again with each message.",
                    ),
                ],
            )],
        );
        let view = page(
            mtm,
            &[
                &title(mtm, "General"),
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
        let open = Action::Login(LoginAction::OpenSystemSettings);
        self.system_settings
            .set(login.blocked.then_some(("Open Login Items…", open)));

        for row in &self.permissions {
            row.render(model);
        }

        let general = model.general();
        let can_change = model.can_change();
        self.theme.set(
            THEMES
                .iter()
                .map(|(theme, title)| (*title, Action::General(GeneralAction::Theme(*theme))))
                .collect(),
        );
        self.theme.select(general.theme);
        self.theme.view().setEnabled(can_change);
        self.sounds.set(general.plays_sounds, can_change);
        self.keep.set(
            KEEP_CHOICES
                .iter()
                .map(|(days, title)| (*title, Action::General(GeneralAction::Keep(*days))))
                .collect(),
        );
        self.keep.select(general.keep);
        self.keep.view().setEnabled(can_change);
        self.question.set(general.question.as_ref());
        let asks = general.question.is_some();
        self.answers.setHidden(!asks);
        let answer = |title, action| asks.then_some((title, Action::General(action)));
        self.confirm
            .set(answer("Delete Older", GeneralAction::ConfirmKeep));
        self.cancel.set(answer("Cancel", GeneralAction::CancelKeep));
    }
}
