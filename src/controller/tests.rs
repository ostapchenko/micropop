//! The controller on a fake platform.

use crate::audio::AudioService;
use crate::clipboard::CopyError;
use crate::config::behavior::TYPE_DELAY;
use crate::controller::Controller;
use crate::controller::Popup;
use crate::controller::Session;
use crate::controller::Sound;
use crate::controller::TICK;
use crate::controller::Timer;
use crate::controller::inserting::ENTER_CHECK;
use crate::controller::inserting::FOCUS_DELAY;
use crate::controller::platform::Archive;
use crate::controller::platform::Asking;
use crate::controller::platform::GlobalShortcuts;
use crate::controller::platform::Keys;
use crate::controller::platform::Platform;
use crate::controller::platform::Popups;
use crate::controller::platform::Preferences;
use crate::controller::platform::Speech;
use crate::controller::platform::Typing;
use crate::dictation::Event;
use crate::dictation::State;
use crate::dictation::Status;
use crate::history_model::Deletion;
use crate::history_model::Load;
use crate::history_model::View;
use crate::microphones::Device;
use crate::microphones::Devices;
use crate::notice::Notice;
use crate::notice::NoticeAction;
use crate::prompting::Cursor;
use crate::prompts::Prompt;
use crate::secrets::ApiKey;
use crate::secrets::SecretError;
use crate::services::Failure;
use crate::services::FailureKind;
use crate::services::Switcher;
use crate::settings::OptionValues;
use crate::settings::{Settings, Theme};
use crate::settings_model::SettingsModel;
use crate::settings_model::Test;
use crate::settings_model::TestedKey;
use crate::settings_model::{Action, GeneralAction, Permission};
use crate::shortcuts;
use crate::shortcuts::ShortcutError;
use crate::speech::core::SpeechEvent;
use crate::speech::microphone::MicAccess;
use crate::store::DictationEntry;
use crate::store::PromptingEntry;
use crate::store::Record;
use crate::store::SaveKind;
use crate::store::StoreError;
use crate::text::Request;
use crate::text::Sending;
use crate::text::TextService;
use crate::typing::Readiness;
use crate::typing::RunningApp;
use crate::typing::TypingError;
use crate::ui::dictation_popup::Stage;
use crate::ui::prompting_popup::Scene;
use crate::ui::translation_popup::Scene as TranslationScene;
use global_hotkey::hotkey::HotKey;
use std::cell::RefCell;
use std::mem;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use std::vec;

use tempfile::TempDir;

use super::*;
use crate::audio;
use crate::dictation::Next;
use crate::store::{About, Kind, Store, Translated, TranslationEntry};
use crate::text::{self, Role};
use crate::ui::prompting_popup;
use crate::voice::{Passage, Reading};
use tokio::sync::oneshot;

const ENTER: Event = Event::Enter { repeat: false };
const KEY: &str = "secret-key";

/// What the controller had done, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "a test keeps a handful")]
pub(super) enum Call {
    Show,
    BringBack,
    Focus,
    Hide,
    HideApp,
    FocusWindow,
    LoadHistory(usize),
    ShowHistory,
    RenderHistory,
    CloseHistory,
    ShowAbout,
    CloseAbout,
    ShowSettings,
    RenderSettings,
    CloseSettings,
    StoreSettings(Settings),
    FindLogin,
    ChangeLogin(bool),
    OpenLoginItems,
    OpenPrivacySettings(Permission),
    FindKey(String),
    SaveKey(String, ApiKey),
    TestKey(Test, String, TestedKey),
    TestTextKey(String, TestedKey),
    LoadModels(String),
    RemoveShortcut(String),
    Send(ApiKey, Request),
    LoadPrompting(i64),
    PauseShortcuts,
    ResumeShortcuts,
    Render,
    ReadSelection,
    /// The provider, the text and the language.
    ReadAloud(&'static str, String, String),
    ReadKey(String),
    RequestMicrophone,
    StartSpeech(OptionValues),
    ChangeLanguage(OptionValues),
    SwitchMicrophone(Option<Device>),
    FinishSpeech,
    TickSpeech,
    StopSpeech,
    Play(Sound),
    Copy(String),
    RequestTypingAccess,
    Type(char),
    LoadSettings,
    SetShortcut(String, HotKey),
    Save(String, Status),
    Discard,
    Flush,
    After(Duration, Timer),
}

/// A voice provider. Only `macos` speaks Hebrew, and nobody speaks Japanese.
struct FakeVoice(&'static str);

impl VoiceService for FakeVoice {
    fn id(&self) -> &'static str {
        self.0
    }

    fn name(&self) -> &'static str {
        self.0
    }

    fn help(&self) -> &'static str {
        ""
    }

    fn account(&self) -> Option<String> {
        (self.0 == "deepgram").then(|| "audio.deepgram".into())
    }

    fn speaks(&self, language: &str) -> bool {
        match language {
            "ja" => false,
            "he" => self.0 == "macos",
            _ => true,
        }
    }

    fn read(
        &self,
        _mtm: objc2::MainThreadMarker,
        _rt: &tokio::runtime::Handle,
        _key: ApiKey,
        _text: String,
        _language: &str,
        _on_end: crate::voice::OnEnd,
    ) -> Reading {
        unreachable!("the platform is fake")
    }
}

type Log = Rc<RefCell<Vec<Call>>>;

pub(super) struct FakeSpeech(Log);

impl Speech for FakeSpeech {
    fn finish(&mut self) {
        self.0.borrow_mut().push(Call::FinishSpeech);
    }

    fn tick(&mut self) {
        self.0.borrow_mut().push(Call::TickSpeech);
    }
}

impl Drop for FakeSpeech {
    fn drop(&mut self) {
        self.0.borrow_mut().push(Call::StopSpeech);
    }
}

/// Records every call. History is a real database in a temporary folder.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a separate fact about the Mac that a test sets"
)]
pub(super) struct FakePlatform {
    log: Log,
    pub(super) store: Store,
    /// Pages of History asked for and not answered yet.
    pub(super) loads: Vec<Load>,
    _folder: TempDir,
    pub(super) access: MicAccess,
    pub(super) readiness: Readiness,
    pub(super) opens_links: bool,
    pub(super) copy_result: Result<(), CopyError>,
    typing_result: Result<(), TypingError>,
    pub(super) shortcut_result: Result<(), ShortcutError>,
    shown: Option<(Stage, String, Option<Notice>)>,
    pub(super) active: bool,
    enter_down: bool,
    modifier_down: bool,
    /// The microphones speech sessions were started with.
    pub(super) started_with: Vec<Option<Device>>,
    pub(super) microphone_loads: usize,
    front_app: Option<RunningApp>,
    /// The pop-up the calls were about last.
    pub(super) popup: Option<Popup>,
    /// Whether the prompt pop-up has the keyboard.
    pub(super) chat_focused: bool,
    pub(super) cursor: Cursor,
    /// What the translation pop-up shows.
    pub(super) desk: Option<DeskShown>,
    /// What the prompt pop-up shows.
    pub(super) scene: Option<SceneShown>,
    /// Tells for each answer asked for whether it still runs.
    pub(super) sent: Vec<oneshot::Receiver<()>>,
    /// Tells for each text read aloud whether it still is.
    pub(super) voices: Vec<oneshot::Receiver<()>>,
    pub(super) voice: Option<Session>,
    /// What the pop-up shows as being read aloud.
    pub(super) reading: Option<Passage>,
    pub(super) menu: Vec<String>,
    /// What the language menu offers.
    pub(super) languages: Option<Switcher>,
    pub(super) theme: Theme,
}

/// A scene without what it borrows.
#[derive(Debug, Clone)]
pub(super) struct SceneShown {
    pub(super) title: String,
    pub(super) messages: Vec<(Role, String, bool)>,
    pub(super) draft: String,
    pub(super) listening: prompting_popup::Listening,
    pub(super) answering: bool,
    pub(super) notice: Option<Notice>,
}

/// As [`SceneShown`], for a translation.
#[derive(Debug, Clone)]
pub(super) struct DeskShown {
    pub(super) source: String,
    pub(super) result: String,
    pub(super) from: Option<String>,
    pub(super) to: String,
    pub(super) notice: Option<Notice>,
}

impl FakePlatform {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self {
            log: Log::default(),
            store: Store::open(&folder.path().join(crate::config::app::DATABASE)).unwrap(),
            loads: Vec::new(),
            _folder: folder,
            access: MicAccess::Allowed,
            readiness: Readiness::Ready,
            opens_links: true,
            copy_result: Ok(()),
            typing_result: Ok(()),
            shortcut_result: Ok(()),
            shown: None,
            active: false,
            enter_down: false,
            modifier_down: false,
            started_with: Vec::new(),
            microphone_loads: 0,
            front_app: Some(RunningApp(1)),
            popup: None,
            chat_focused: true,
            cursor: Cursor::default(),
            desk: None,
            scene: None,
            sent: Vec::new(),
            voices: Vec::new(),
            voice: None,
            reading: None,
            menu: Vec::new(),
            languages: None,
            theme: Theme::default(),
        }
    }

    fn log(&self, call: Call) {
        self.log.borrow_mut().push(call);
    }
}

impl Keys for FakePlatform {
    fn read_key(&mut self, _session: Session, account: String) {
        self.log(Call::ReadKey(account));
    }
}

impl Listening for FakePlatform {
    type Speech = FakeSpeech;

    fn microphone_access(&mut self) -> MicAccess {
        self.access
    }

    fn request_microphone(&mut self, _session: Session) {
        self.log(Call::RequestMicrophone);
    }

    fn start_speech(
        &mut self,
        _session: Session,
        service: Arc<dyn AudioService>,
        key: ApiKey,
        options: OptionValues,
        device: Option<Device>,
    ) {
        self.started_with.push(device);
        assert_eq!((service.id(), key.as_str()), ("deepgram", KEY));
        self.log(Call::StartSpeech(options));
    }

    fn switch_microphone(
        &mut self,
        _session: Session,
        _speech: &FakeSpeech,
        device: Option<Device>,
    ) {
        self.log(Call::SwitchMicrophone(device));
    }

    fn change_language(
        &mut self,
        _speech: &FakeSpeech,
        _service: Arc<dyn AudioService>,
        key: ApiKey,
        options: OptionValues,
    ) {
        assert_eq!(key.as_str(), KEY);
        self.log(Call::ChangeLanguage(options));
    }

    fn load_microphones(&mut self) {
        self.microphone_loads += 1;
    }

    fn play(&mut self, sound: Sound) {
        self.log(Call::Play(sound));
    }
}

impl Asking for FakePlatform {
    fn send(
        &mut self,
        _session: Session,
        service: Arc<dyn TextService>,
        key: ApiKey,
        request: Request,
    ) -> Sending {
        assert_eq!(service.needs_key(), !key.is_empty());
        self.log(Call::Send(key, request));
        let (cancel, cancelled) = oneshot::channel();
        self.sent.push(cancelled);
        Sending::new(cancel)
    }
}

impl Speaking for FakePlatform {
    fn read_aloud(
        &mut self,
        session: Session,
        service: Arc<dyn VoiceService>,
        _key: ApiKey,
        text: String,
        language: &str,
    ) -> Reading {
        self.voice = Some(session);
        self.log(Call::ReadAloud(service.id(), text, language.into()));
        let (cancel, cancelled) = oneshot::channel::<()>();
        self.voices.push(cancelled);
        Reading::new(cancel)
    }

    fn show_reading(&mut self, passage: Option<Passage>) {
        self.reading = passage;
    }
}

impl Selection for FakePlatform {
    fn read_selection(&mut self, _session: Session) {
        self.log(Call::ReadSelection);
    }
}

impl Popups for FakePlatform {
    fn show(&mut self, popup: Popup) {
        self.popup = Some(popup);
        self.log(Call::Show);
    }

    fn bring_back(&mut self, popup: Popup) {
        self.popup = Some(popup);
        self.log(Call::BringBack);
    }

    fn focus(&mut self, popup: Popup) {
        self.popup = Some(popup);
        self.log(Call::Focus);
    }

    fn hide(&mut self, popup: Popup) {
        self.popup = Some(popup);
        self.log(Call::Hide);
    }

    fn hide_app(&mut self) {
        self.log(Call::HideApp);
    }

    fn focus_window(&mut self) {
        self.log(Call::FocusWindow);
    }

    fn is_active(&mut self) -> bool {
        self.active
    }

    fn render(&mut self, stage: &Stage, text: &str, notice: Option<&Notice>) {
        self.shown = Some((stage.clone(), text.into(), notice.cloned()));
        self.log(Call::Render);
    }

    fn render_prompting(&mut self, scene: &Scene<'_>, notice: Option<&Notice>) {
        let prompting = scene.prompting;
        self.scene = Some(SceneShown {
            title: scene.title.into(),
            messages: prompting
                .messages()
                .iter()
                .map(|one| (one.role, one.text.clone(), one.complete))
                .collect(),
            draft: prompting.draft().into(),
            listening: scene.listening,
            answering: prompting.is_answering(),
            notice: notice.cloned(),
        });
        self.log(Call::Render);
    }

    fn render_translation(&mut self, scene: &TranslationScene<'_>, notice: Option<&Notice>) {
        let translation = scene.translation;
        self.desk = Some(DeskShown {
            source: translation.source().into(),
            result: translation.result().into(),
            from: translation.from().map(str::to_owned),
            to: translation.to().into(),
            notice: notice.cloned(),
        });
        self.log(Call::Render);
    }

    fn has_keyboard(&mut self, _popup: Popup) -> bool {
        self.chat_focused
    }

    fn cursor(&mut self, _popup: Popup) -> Cursor {
        self.cursor.clone()
    }

    fn show_microphones(&mut self, _devices: &Devices, _chosen: Option<&Device>) {}

    fn show_languages(&mut self, languages: Option<&Switcher>) {
        self.languages = languages.cloned();
    }
}

impl Typing for FakePlatform {
    fn enter_is_down(&mut self) -> bool {
        self.enter_down
    }

    fn modifier_is_down(&mut self) -> bool {
        self.modifier_down
    }

    fn copy(&mut self, text: &str) -> Result<(), CopyError> {
        self.log(Call::Copy(text.into()));
        self.copy_result
    }

    fn typing_readiness(&mut self) -> Readiness {
        self.readiness
    }

    fn request_typing_access(&mut self) {
        self.log(Call::RequestTypingAccess);
    }

    fn front_app(&mut self) -> Option<RunningApp> {
        self.front_app
    }

    fn type_character(&mut self, character: char) -> Result<(), TypingError> {
        self.log(Call::Type(character));
        self.typing_result
    }
}

impl GlobalShortcuts for FakePlatform {
    fn pause_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.log(Call::PauseShortcuts);
        Ok(())
    }

    fn resume_shortcuts(&mut self) -> Result<(), ShortcutError> {
        self.log(Call::ResumeShortcuts);
        Ok(())
    }

    fn set_shortcut(&mut self, name: &str, key: HotKey) -> Result<(), ShortcutError> {
        self.log(Call::SetShortcut(name.into(), key));
        self.shortcut_result.clone()
    }

    fn remove_shortcut(&mut self, name: &str) -> Result<(), ShortcutError> {
        self.log(Call::RemoveShortcut(name.into()));
        Ok(())
    }

    fn show_prompts(&mut self, prompts: &[Prompt]) {
        self.menu = prompts.iter().map(|one| one.title().to_owned()).collect();
    }
}

impl Preferences for FakePlatform {
    fn load_settings(&mut self) {
        self.log(Call::LoadSettings);
    }

    fn store_settings(&mut self, settings: Settings) {
        self.log(Call::StoreSettings(settings));
    }

    fn use_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    fn show_settings(&mut self, _settings: &SettingsModel) {
        self.log(Call::ShowSettings);
    }

    fn render_settings(&mut self, _settings: &SettingsModel) {
        self.log(Call::RenderSettings);
    }

    fn close_settings(&mut self) {
        self.log(Call::CloseSettings);
    }

    fn find_login(&mut self) {
        self.log(Call::FindLogin);
    }

    fn change_login(&mut self, on: bool) {
        self.log(Call::ChangeLogin(on));
    }

    fn open_login_items(&mut self) {
        self.log(Call::OpenLoginItems);
    }

    fn open_privacy_settings(&mut self, permission: Permission) -> bool {
        self.log(Call::OpenPrivacySettings(permission));
        self.opens_links
    }

    fn find_key(&mut self, account: String) {
        self.log(Call::FindKey(account));
    }

    fn save_key(&mut self, account: String, key: ApiKey) {
        self.log(Call::SaveKey(account, key));
    }

    fn test_key(
        &mut self,
        test: Test,
        _service: Arc<dyn AudioService>,
        account: String,
        key: TestedKey,
    ) {
        self.log(Call::TestKey(test, account, key));
    }

    fn test_text_key(
        &mut self,
        _test: Test,
        _service: Arc<dyn TextService>,
        account: String,
        key: TestedKey,
    ) {
        self.log(Call::TestTextKey(account, key));
    }

    fn load_models(&mut self, _service: Arc<dyn TextService>, account: String) {
        self.log(Call::LoadModels(account));
    }
}

impl Archive for FakePlatform {
    fn save(&mut self, entry: &DictationEntry, text: String, status: Status) {
        entry.save(&mut self.store, &text, status).unwrap();
        self.log(Call::Save(text, status));
    }

    fn discard(&mut self, entry: &DictationEntry) {
        entry.discard(&mut self.store).unwrap();
        self.log(Call::Discard);
    }

    fn note_edit(&mut self, entry: &DictationEntry) {
        entry.edited(&mut self.store).unwrap();
    }

    fn save_prompting(&mut self, entry: &PromptingEntry, record: Record, kind: SaveKind) {
        entry.save(&mut self.store, &record, kind).unwrap();
    }

    fn save_translation(&mut self, entry: &TranslationEntry, translated: Translated) {
        entry.save(&mut self.store, &translated).unwrap();
    }

    fn load_prompting(&mut self, id: i64) {
        self.log(Call::LoadPrompting(id));
    }

    fn purge_history(&mut self, before_ms: i64) {
        self.store.delete_before(before_ms).unwrap();
    }

    fn delete(&mut self, deletion: Deletion) {
        deletion.carry_out(&mut self.store).unwrap();
    }

    fn load_history(&mut self, load: Load) {
        self.loads.push(load);
        self.log(Call::LoadHistory(load.page));
    }

    fn show_history(&mut self, _view: &View) {
        self.log(Call::ShowHistory);
    }

    fn render_history(&mut self, _view: &View) {
        self.log(Call::RenderHistory);
    }

    fn close_history(&mut self) {
        self.log(Call::CloseHistory);
    }

    fn flush(&mut self) {
        self.log(Call::Flush);
    }
}

impl Platform for FakePlatform {
    fn show_about(&mut self) {
        self.log(Call::ShowAbout);
    }

    fn close_about(&mut self) {
        self.log(Call::CloseAbout);
    }

    fn after(&mut self, delay: Duration, _session: Session, timer: Timer) {
        self.log(Call::After(delay, timer));
    }
}

/// A controller on a fake platform, with a clock the test moves by hand.
pub(super) struct Rig {
    pub(super) controller: Controller<FakePlatform>,
    pub(super) now: Instant,
}

impl Rig {
    /// Launched, but without its settings yet.
    pub(super) fn launched() -> Self {
        Self::launched_by(false)
    }

    fn launched_by(login: bool) -> Self {
        let mut controller = Controller::new(
            FakePlatform::new(),
            audio::all(),
            text::all(),
            vec![
                Arc::new(FakeVoice("macos")),
                Arc::new(FakeVoice("deepgram")),
            ],
        );
        controller.launch(login);
        Self {
            controller,
            now: Instant::now(),
        }
    }

    /// Running with the first pop-up closed and nothing recorded in the log.
    pub(super) fn idle() -> Self {
        let mut rig = Self::launched();
        rig.load(Settings::default());
        rig.popup(Event::Escape);
        rig.calls();
        rig
    }

    /// Listening, with nothing recorded in the log.
    pub(super) fn listening() -> Self {
        let mut rig = Self::idle();
        rig.open();
        rig.key();
        rig.started();
        rig.calls();
        rig
    }

    /// Finished with this text, and nothing recorded in the log.
    pub(super) fn finished(text: &str) -> Self {
        let mut rig = Self::listening();
        rig.finish_with(text);
        rig.calls();
        rig
    }

    fn load(&mut self, settings: Settings) {
        self.controller.settings_loaded(Ok(settings), self.now);
    }

    pub(super) fn open(&mut self) {
        self.controller.start_dictation(self.now);
    }

    /// The dictation opened last.
    fn session(&self) -> Session {
        Session(self.controller.sessions)
    }

    pub(super) fn key(&mut self) {
        self.key_result(Ok(Some(ApiKey::new(KEY))));
    }

    pub(super) fn key_result(&mut self, key: Result<Option<ApiKey>, SecretError>) {
        self.controller.key_read(self.session(), key, self.now);
    }

    fn answer(&mut self, granted: bool) {
        self.controller
            .microphone_answered(self.session(), granted, self.now);
    }

    pub(super) fn started(&mut self) {
        self.started_for(self.session());
    }

    fn started_for(&mut self, session: Session) {
        let speech = FakeSpeech(Rc::clone(&self.controller.platform.log));
        self.controller
            .speech_started(session, Ok(speech), self.now);
    }

    fn speech(&mut self, event: SpeechEvent) {
        self.controller
            .speech_event(self.session(), event, self.now);
    }

    pub(super) fn say(&mut self, text: &str) {
        self.speech(SpeechEvent::Text(text.into()));
    }

    pub(super) fn finish_with(&mut self, text: &str) {
        self.say(text);
        self.popup(ENTER);
        self.speech(SpeechEvent::Finished);
    }

    pub(super) fn popup(&mut self, event: Event) {
        self.controller.popup_event(event, self.now);
    }

    /// Lets the typing start and run to its end.
    pub(super) fn insert(&mut self) {
        self.timer(Timer::Insert);
        while self
            .controller
            .open
            .as_ref()
            .is_some_and(|open| matches!(open.leaving, Leaving::Typing { .. }))
        {
            self.timer(Timer::Type);
        }
    }

    fn away(&mut self) {
        self.controller.away(self.now);
    }

    pub(super) fn timer(&mut self, timer: Timer) {
        let popup = self.controller.open.as_ref().map(|open| open.session);
        let session = popup
            .filter(|_| timer != Timer::Tick)
            .unwrap_or(self.session());
        self.controller.timer(session, timer, self.now);
    }

    pub(super) fn pass(&mut self, time: Duration) {
        self.now += time;
    }

    /// The calls since the last time this was asked.
    pub(super) fn calls(&mut self) -> Vec<Call> {
        mem::take(&mut *self.controller.platform.log.borrow_mut())
    }

    pub(super) fn is_open(&self) -> bool {
        self.controller.open.is_some()
    }

    fn stage(&self) -> Stage {
        self.controller.platform.shown.clone().unwrap().0
    }

    fn shown_state(&self) -> State {
        match self.stage() {
            Stage::Running(state) => state,
            Stage::Starting | Stage::WaitingForPermission => panic!("still starting"),
        }
    }

    fn shown_text(&self) -> String {
        self.controller.platform.shown.clone().unwrap().1
    }

    fn notice(&self) -> Option<Notice> {
        self.controller.platform.shown.clone().unwrap().2
    }

    /// The words of the notice.
    pub(super) fn notice_text(&self) -> String {
        match self.notice() {
            Some(Notice::Error { text, .. } | Notice::Warning(text) | Notice::Info(text)) => text,
            None => String::new(),
        }
    }

    fn notice_action(&self) -> Option<NoticeAction> {
        match self.notice() {
            Some(Notice::Error { action, .. }) => action,
            Some(Notice::Warning(_) | Notice::Info(_)) | None => None,
        }
    }

    /// History, oldest first.
    fn history(&mut self) -> Vec<(String, Status)> {
        let page = self
            .controller
            .platform
            .store
            .page(Some(Kind::Dictation), 0)
            .unwrap();
        page.entries
            .into_iter()
            .rev()
            .map(|entry| match entry.about {
                About::Dictation(status) => (entry.text, status),
                About::Prompting { .. } | About::Translation { .. } => panic!("not a dictation"),
            })
            .collect()
    }
}

fn failure(kind: FailureKind) -> Failure {
    Failure {
        kind,
        message: "It broke.".into(),
    }
}

fn saved(text: &str, status: Status) -> Call {
    Call::Save(text.into(), status)
}

/// What was typed.
pub(super) fn typed(calls: &[Call]) -> String {
    calls
        .iter()
        .filter_map(|call| match call {
            Call::Type(character) => Some(*character),
            _ => None,
        })
        .collect()
}

fn tick() -> Call {
    Call::After(TICK, Timer::Tick)
}

fn starts_speech(calls: &[Call]) -> bool {
    calls
        .iter()
        .any(|call| matches!(call, Call::StartSpeech(_)))
}

// Launch

#[test]
fn launch_loads_the_settings_before_anything_else() {
    let mut rig = Rig::launched();

    rig.open();

    assert_eq!(rig.calls(), [Call::LoadSettings]);
    assert!(!rig.is_open());
}

fn sets(name: &str, combination: &str) -> Call {
    Call::SetShortcut(name.into(), shortcuts::parse(combination).unwrap())
}

#[test]
fn loaded_settings_set_the_shortcut_and_open_the_first_dictation() {
    let mut rig = Rig::launched();
    rig.calls();

    rig.load(Settings::default());

    assert_eq!(
        rig.calls(),
        [
            sets("dictation", "ctrl+shift+KeyM"),
            sets("translation", "ctrl+shift+KeyT"),
            sets("prompt.refine", "ctrl+shift+KeyE"),
            sets("prompt.question", "ctrl+shift+KeyQ"),
            Call::After(Duration::from_hours(1), Timer::Purge),
            Call::Render,
            Call::Show,
            tick(),
            Call::ReadKey("audio.deepgram".into()),
        ]
    );
    assert_eq!(rig.notice(), None);
}

#[test]
fn opened_at_login_it_sets_the_shortcuts_but_does_not_dictate() {
    let mut rig = Rig::launched_by(true);
    rig.calls();

    rig.load(Settings::default());

    assert!(!rig.is_open());
    let calls = rig.calls();
    assert!(calls.contains(&sets("dictation", "ctrl+shift+KeyM")));
    assert!(!calls.contains(&Call::Show), "{calls:?}");

    rig.open();
    assert!(rig.is_open());
}

#[test]
fn opening_micropop_starts_no_dictation_if_the_owner_prefers_to_wait() {
    let waiting = || Settings {
        dictate_when_opened: false,
        ..Settings::default()
    };
    let mut rig = Rig::launched();
    rig.load(waiting());
    assert!(!rig.is_open());

    let mut rig = Rig::launched();
    rig.open();
    rig.load(waiting());
    assert!(rig.is_open(), "asked for while loading");
}

#[test]
fn the_theme_is_there_from_the_start_and_changes_at_once() {
    let mut rig = Rig::launched();
    rig.load(Settings {
        theme: Theme::Dark,
        ..Settings::default()
    });
    assert_eq!(rig.controller.platform.theme, Theme::Dark);
    rig.controller.open_settings(rig.now);
    let light = Action::General(GeneralAction::Theme(Theme::Light));
    rig.controller.settings_action(light);
    assert_eq!(rig.controller.platform.theme, Theme::Light);
}

/// The sounds played, in order.
fn sounds(rig: &mut Rig) -> Vec<Sound> {
    let calls = rig.calls();
    let sounds = calls.iter().filter_map(|call| match call {
        Call::Play(sound) => Some(*sound),
        _ => None,
    });
    sounds.collect()
}

#[test]
fn listening_is_heard_to_start_and_stop_once_each_if_wanted() {
    for wanted in [true, false] {
        for end in [ENTER, Event::Escape, Event::Submit] {
            let mut rig = Rig::launched();
            rig.load(Settings {
                sounds: wanted,
                ..Settings::default()
            });
            rig.key();
            assert_eq!(sounds(&mut rig), [], "not listening yet");
            rig.started();
            rig.say("hello");
            let expected: &[Sound] = if wanted { &[Sound::Listening] } else { &[] };
            assert_eq!(sounds(&mut rig), expected);

            rig.popup(end);
            if rig.is_open() {
                rig.finish_with("hello");
            }
            let expected: &[Sound] = if wanted { &[Sound::Stopped] } else { &[] };
            assert_eq!(sounds(&mut rig), expected);
        }
    }
}

#[test]
fn a_dictation_asked_for_right_after_login_opens_once_it_can() {
    let mut rig = Rig::launched_by(true);
    rig.open();
    assert!(!rig.is_open());
    rig.load(Settings::default());
    assert!(rig.is_open());
}

#[test]
fn unreadable_settings_give_the_defaults_and_a_warning() {
    let mut rig = Rig::launched();
    rig.calls();

    rig.controller
        .settings_loaded(Err(StoreError::UnknownVersion), rig.now);

    assert!(rig.notice_text().contains("default settings"));
    let calls = rig.calls();
    assert!(matches!(&calls[0], Call::SetShortcut(name, _) if name == "dictation"));
    assert_eq!(calls.last(), Some(&Call::ReadKey("audio.deepgram".into())));
}

#[test]
fn a_warning_is_shown_in_one_pop_up_only() {
    let mut rig = Rig::launched();
    rig.controller
        .settings_loaded(Err(StoreError::UnknownVersion), rig.now);

    rig.popup(Event::Escape);
    rig.open();

    assert_eq!(rig.notice(), None);
}

#[test]
fn a_failure_does_not_hide_a_warning() {
    let mut rig = Rig::launched();
    rig.controller
        .settings_loaded(Err(StoreError::UnknownVersion), rig.now);

    rig.key_result(Ok(None));

    assert!(rig.notice_text().contains("default settings"));
    assert!(rig.notice_text().contains("No API key"));
    assert_eq!(rig.notice_action(), Some(NoticeAction::OpenAudioSettings));
}

#[test]
fn a_refused_shortcut_is_reported_and_dictation_opens_all_the_same() {
    let mut rig = Rig::launched();
    rig.controller.platform.shortcut_result = Err(ShortcutError::Refused("taken".into()));

    rig.load(Settings::default());

    assert!(rig.is_open());
    assert!(rig.notice_text().contains("Dictate in the menu bar"));
    assert!(rig.notice_text().contains("taken"));
}

#[test]
fn an_unusable_saved_shortcut_is_reported() {
    let mut rig = Rig::launched();
    let mut settings = Settings::default();
    settings.shortcuts.insert("dictation".into(), "KeyM".into());

    rig.load(settings);

    assert!(rig.notice_text().contains("shortcut does not work"));
}

// Starting

#[test]
fn the_pop_up_is_visible_before_the_microphone_is_opened() {
    let mut rig = Rig::idle();

    rig.open();
    rig.key();

    assert_eq!(
        rig.calls(),
        [
            Call::Render,
            Call::Show,
            tick(),
            Call::ReadKey("audio.deepgram".into()),
            Call::StartSpeech(OptionValues::new()),
        ]
    );
}

#[test]
fn the_options_of_the_service_are_passed_on() {
    let options = OptionValues::from([("languages".into(), vec!["uk".into()])]);
    let mut settings = Settings::default();
    settings
        .options
        .insert("audio.deepgram".into(), options.clone());
    let mut rig = Rig::launched();
    rig.load(settings);

    rig.key();

    assert_eq!(rig.calls().last(), Some(&Call::StartSpeech(options)));
}

#[test]
fn without_a_key_the_microphone_never_starts() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::NotAsked;

    rig.open();
    rig.key_result(Ok(None));

    assert!(matches!(
        rig.shown_state(),
        State::Failed(Failure {
            kind: FailureKind::NoKey,
            ..
        })
    ));
    assert_eq!(rig.notice_text(), "No API key is saved for Deepgram.");
    assert_eq!(rig.notice_action(), Some(NoticeAction::OpenAudioSettings));
    let calls = rig.calls();
    assert!(!starts_speech(&calls));
    assert!(!calls.contains(&Call::RequestMicrophone));
}

#[test]
fn a_keychain_error_is_explained() {
    let mut rig = Rig::idle();

    rig.open();
    rig.key_result(Err(SecretError::Unreadable));

    assert_eq!(rig.notice_text(), "The saved key could not be read.");
    assert_eq!(rig.notice_action(), Some(NoticeAction::OpenAudioSettings));
    assert!(!starts_speech(&rig.calls()));
}

#[test]
fn an_unknown_service_is_explained() {
    let mut rig = Rig::launched();
    rig.calls();

    rig.load(Settings {
        audio: "gone".into(),
        ..Settings::default()
    });

    assert_eq!(
        rig.notice_text(),
        "The chosen audio provider is not available."
    );
    assert!(
        !rig.calls()
            .iter()
            .any(|call| matches!(call, Call::ReadKey(_)))
    );
}

#[test]
fn listening_starts_whenever_permission_is_given() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::NotAsked;
    rig.open();
    rig.key();
    assert_eq!(rig.stage(), Stage::WaitingForPermission);
    let calls = rig.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        [Call::RequestMicrophone, Call::Render]
    );

    for _ in 0..240 {
        rig.pass(TICK);
        rig.timer(Timer::Tick);
    }
    assert_eq!(rig.stage(), Stage::WaitingForPermission);
    assert!(!starts_speech(&rig.calls()));

    rig.controller.platform.access = MicAccess::Allowed;
    rig.answer(true);
    rig.key();
    rig.started();
    assert_eq!(
        rig.calls(),
        [
            Call::Focus,
            Call::Render,
            Call::ReadKey("audio.deepgram".into()),
            Call::StartSpeech(OptionValues::new()),
            Call::Render,
        ]
    );
    assert_eq!(rig.shown_state(), State::Listening);
    rig.say("hello");
    assert_eq!(rig.shown_text(), "hello");
}

#[test]
fn a_refused_microphone_is_explained() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::NotAsked;
    rig.open();
    rig.key();

    rig.answer(false);

    assert!(matches!(
        rig.shown_state(),
        State::Failed(Failure {
            kind: FailureKind::MicBlocked,
            ..
        })
    ));
    assert_eq!(
        rig.notice_action(),
        Some(NoticeAction::OpenMicrophoneSettings)
    );
    assert!(!starts_speech(&rig.calls()));
}

#[test]
fn a_blocked_microphone_is_not_asked_for() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::Blocked;

    rig.open();
    rig.key();

    assert_eq!(
        rig.notice_action(),
        Some(NoticeAction::OpenMicrophoneSettings)
    );
    let calls = rig.calls();
    assert!(!starts_speech(&calls));
    assert!(!calls.contains(&Call::RequestMicrophone));
}

#[test]
fn a_microphone_that_does_not_open_is_explained() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();

    rig.controller.speech_started(
        rig.session(),
        Err(failure(FailureKind::NoMicrophone)),
        rig.now,
    );

    assert_eq!(
        rig.shown_state(),
        State::Failed(failure(FailureKind::NoMicrophone))
    );
    assert_eq!(rig.notice_text(), "It broke.");
    assert_eq!(rig.notice_action(), None);
}

#[test]
fn listening_is_shown_only_once_the_microphone_is_on() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::NotAsked;

    rig.open();
    assert_eq!(rig.stage(), Stage::Starting);
    rig.key();
    assert_eq!(rig.stage(), Stage::WaitingForPermission);
    rig.controller.platform.access = MicAccess::Allowed;
    rig.answer(true);
    assert_eq!(rig.stage(), Stage::Starting);
    rig.key();
    rig.timer(Timer::Tick);
    assert_eq!(rig.stage(), Stage::Starting);

    rig.started();
    assert_eq!(rig.stage(), Stage::Running(State::Listening));
    rig.popup(ENTER);
    assert_eq!(
        rig.stage(),
        Stage::Running(State::Finishing { next: Next::Review })
    );
}

#[test]
fn dictate_in_the_menu_only_focuses_an_open_pop_up() {
    let mut rig = Rig::listening();
    rig.open();
    assert_eq!(rig.calls(), [Call::Focus]);

    let mut rig = Rig::finished("hello");
    rig.open();
    assert_eq!(rig.calls(), [Call::Focus]);
}

// Ending early

#[test]
fn escape_while_the_microphone_opens_stops_it_as_soon_as_it_is_open() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();

    rig.popup(Event::Escape);
    assert!(!rig.is_open());
    rig.calls();
    rig.started();

    assert_eq!(rig.calls(), [Call::StopSpeech]);
}

#[test]
fn enter_while_the_microphone_opens_finishes_once_it_is_open() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();
    rig.popup(ENTER);
    assert_eq!(rig.shown_state(), State::Finishing { next: Next::Review });
    rig.calls();

    rig.started();
    assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);

    rig.say("yes");
    rig.speech(SpeechEvent::Finished);
    assert_eq!(rig.shown_state(), State::Finished);
    assert_eq!(rig.shown_text(), "yes");
}

#[test]
fn enter_before_the_microphone_is_opened_closes_without_opening_it() {
    let mut rig = Rig::idle();
    rig.open();

    rig.popup(ENTER);
    assert!(!rig.is_open());
    rig.key();

    assert!(!starts_speech(&rig.calls()));
    assert_eq!(rig.history(), []);
}

#[test]
fn a_session_that_fails_before_it_is_handed_over_is_stopped() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();
    rig.speech(SpeechEvent::Failed(failure(FailureKind::KeyRejected)));
    assert_eq!(rig.notice_action(), Some(NoticeAction::OpenAudioSettings));
    rig.calls();

    rig.started();

    assert_eq!(rig.calls(), [Call::StopSpeech]);
    assert_eq!(rig.notice_text(), "It broke.");
}

#[test]
fn words_that_arrive_before_the_session_is_handed_over_are_shown() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();

    rig.say("hello");
    rig.started();

    assert_eq!(rig.shown_text(), "hello");
    assert_eq!(rig.shown_state(), State::Listening);
}

#[test]
fn callbacks_of_an_earlier_dictation_are_ignored() {
    let mut rig = Rig::listening();
    let old = rig.session();
    rig.popup(Event::Escape);
    rig.open();
    rig.calls();

    let now = rig.now;
    rig.controller.key_read(old, Ok(None), now);
    rig.controller.microphone_answered(old, false, now);
    rig.controller
        .speech_event(old, SpeechEvent::Text("old".into()), now);
    rig.controller
        .speech_event(old, SpeechEvent::Failed(failure(FailureKind::Service)), now);
    rig.controller.timer(old, Timer::Tick, now);
    rig.controller.timer(old, Timer::Insert, now);
    assert_eq!(rig.calls(), []);

    rig.started_for(old);
    assert_eq!(rig.calls(), [Call::StopSpeech]);
    assert_eq!(rig.shown_text(), "");
    rig.key();
    assert!(starts_speech(&rig.calls()));
}

// While open

#[test]
fn the_timer_runs_only_while_the_dictation_is_live() {
    let mut rig = Rig::listening();
    rig.timer(Timer::Tick);
    assert_eq!(rig.calls(), [tick(), Call::TickSpeech]);
    rig.popup(ENTER);
    rig.calls();
    rig.timer(Timer::Tick);
    assert_eq!(rig.calls(), [tick(), Call::TickSpeech]);

    let mut failed = Rig::listening();
    failed.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
    let mut closed = Rig::listening();
    closed.popup(Event::Escape);
    for mut rig in [Rig::finished("hello"), failed, closed] {
        rig.calls();
        rig.timer(Timer::Tick);
        assert_eq!(rig.calls(), []);
    }
}

// Leaving the Mac

#[test]
fn leaving_while_listening_turns_the_microphone_off_and_keeps_the_text() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.calls();

    rig.away();
    assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);
    rig.speech(SpeechEvent::Finished);

    assert_eq!(rig.shown_state(), State::Finished);
    assert_eq!(rig.shown_text(), "hello");
    assert_eq!(rig.history(), [("hello".into(), Status::Completed)]);
    assert!(!rig.calls().contains(&Call::Copy("hello".into())));
}

#[test]
fn leaving_after_a_double_enter_inserts_nothing() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.popup(ENTER);
    rig.popup(ENTER);

    rig.away();
    rig.speech(SpeechEvent::Finished);

    assert_eq!(rig.shown_state(), State::Finished);
    assert!(!rig.calls().contains(&Call::Copy("hello".into())));
}

#[test]
fn leaving_before_the_key_is_read_never_opens_the_microphone() {
    let mut rig = Rig::idle();
    rig.open();

    rig.away();
    rig.key();

    assert!(!rig.is_open());
    assert!(!starts_speech(&rig.calls()));
}

#[test]
fn leaving_while_permission_is_asked_for_never_opens_the_microphone() {
    let mut rig = Rig::idle();
    rig.controller.platform.access = MicAccess::NotAsked;
    rig.open();
    rig.key();

    rig.away();
    rig.controller.platform.access = MicAccess::Allowed;
    rig.answer(true);
    rig.key();

    assert!(!rig.is_open());
    assert!(!starts_speech(&rig.calls()));
}

#[test]
fn leaving_while_the_microphone_opens_turns_it_off_as_soon_as_it_is_open() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();

    rig.away();
    rig.calls();
    rig.started();

    assert_eq!(rig.calls(), [Call::FinishSpeech, Call::Render]);
    assert_eq!(rig.shown_state(), State::Finishing { next: Next::Review });
}

#[test]
fn leaving_changes_nothing_unless_a_dictation_is_live() {
    for mut rig in [Rig::idle(), Rig::finished("hello")] {
        rig.away();
        assert_eq!(rig.calls(), []);
    }
}

#[test]
fn live_text_is_saved_by_the_timer() {
    let mut rig = Rig::listening();
    rig.say("hel");
    rig.say("hello");
    rig.pass(Duration::from_secs(1));

    rig.timer(Timer::Tick);

    assert_eq!(
        rig.calls().last(),
        Some(&saved("hello", Status::InProgress))
    );
}

#[test]
fn effects_are_carried_out_in_order() {
    let mut rig = Rig::listening();
    rig.say("hel");
    rig.say("hello");
    rig.calls();

    rig.popup(ENTER);
    assert_eq!(
        rig.calls(),
        [
            Call::FinishSpeech,
            saved("hello", Status::InProgress),
            Call::Render,
        ]
    );
    rig.speech(SpeechEvent::Finished);
    assert_eq!(
        rig.calls(),
        [
            Call::StopSpeech,
            saved("hello", Status::Completed),
            Call::Render,
        ]
    );
    rig.popup(Event::Copy { selection: None });
    assert_eq!(
        rig.calls(),
        [
            Call::Copy("hello".into()),
            saved("hello", Status::Completed),
            Call::Hide,
        ]
    );
}

#[test]
fn a_lost_connection_stops_the_microphone_and_keeps_the_text() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.calls();

    rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));

    assert_eq!(
        rig.calls(),
        [
            Call::StopSpeech,
            saved("hello", Status::Failed),
            Call::Render,
        ]
    );
    assert_eq!(rig.shown_text(), "hello");
    assert_eq!(rig.notice_text(), "It broke.");
    assert_eq!(rig.notice_action(), None);
}

#[test]
fn a_failure_after_the_text_is_complete_changes_nothing() {
    let mut rig = Rig::finished("hello");

    rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
    rig.controller.warn("A warning".into());

    assert_eq!(rig.shown_state(), State::Finished);
    assert_eq!(rig.notice(), Some(Notice::Warning("A warning".into())));
}

#[test]
fn escape_stops_the_microphone_first_and_closes() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.calls();

    rig.popup(Event::Escape);

    assert_eq!(
        rig.calls(),
        [
            Call::StopSpeech,
            saved("hello", Status::Canceled),
            Call::Hide,
        ]
    );
    assert_eq!(rig.history(), [("hello".into(), Status::Canceled)]);
}

// Inserting

#[test]
fn nothing_is_inserted_twice() {
    let mut rig = Rig::finished("hello");
    rig.popup(ENTER);
    rig.calls();

    rig.popup(ENTER);
    rig.popup(Event::InsertButton);
    rig.popup(Event::Escape);
    // The pop-up must not come back and catch the typing.
    rig.open();
    assert_eq!(rig.calls(), []);

    rig.insert();
    rig.insert();
    assert_eq!(typed(&rig.calls()), "hello");
}

#[test]
fn without_permission_the_pop_up_stays_open_with_the_text() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.readiness = Readiness::NeedsPermission;

    rig.popup(ENTER);

    assert_eq!(rig.calls(), [Call::RequestTypingAccess, Call::Render,]);
    assert!(rig.is_open());
    assert_eq!(
        rig.notice_action(),
        Some(NoticeAction::OpenAccessibilitySettings)
    );
}

#[test]
fn permission_to_type_is_asked_for_once_and_not_before_inserting() {
    let mut rig = Rig::launched();
    rig.controller.platform.readiness = Readiness::NeedsPermission;
    rig.load(Settings::default());
    rig.key();
    rig.started();
    rig.finish_with("hello");
    assert!(!rig.calls().contains(&Call::RequestTypingAccess));

    rig.popup(ENTER);
    rig.popup(ENTER);

    let requests = rig
        .calls()
        .iter()
        .filter(|call| **call == Call::RequestTypingAccess)
        .count();
    assert_eq!(requests, 1);
}

#[test]
fn inserting_works_once_permission_is_given() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.readiness = Readiness::NeedsPermission;
    rig.popup(ENTER);
    rig.calls();

    rig.controller.platform.readiness = Readiness::Ready;
    rig.popup(ENTER);
    rig.insert();

    assert_eq!(typed(&rig.calls()), "hello");
    assert!(!rig.is_open());
}

#[test]
fn a_password_field_that_blocks_keys_after_hiding_brings_the_pop_up_back() {
    let mut rig = Rig::finished("hello");
    rig.popup(ENTER);
    rig.calls();

    rig.controller.platform.readiness = Readiness::SecureInput;
    rig.timer(Timer::Insert);

    assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
    assert!(rig.notice_text().contains("password field"));
    assert_eq!(rig.shown_text(), "hello");
    rig.popup(Event::Escape);
    assert!(!rig.is_open());
}

#[test]
fn a_copy_that_failed_is_reported_in_the_next_pop_up() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.copy_result = Err(CopyError);

    rig.popup(Event::Copy { selection: None });
    assert!(!rig.is_open());
    rig.open();

    assert!(rig.notice_text().contains("could not be copied"));
    assert_eq!(rig.history(), [("hello".into(), Status::Completed)]);
}

#[test]
fn a_second_enter_while_finishing_inserts_when_complete() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.popup(ENTER);
    rig.popup(ENTER);
    rig.speech(SpeechEvent::Finished);

    rig.insert();

    assert_eq!(typed(&rig.calls()), "hello");
    assert!(!rig.is_open());
}

#[test]
fn an_insert_waits_until_enter_is_let_go() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.enter_down = true;

    rig.popup(ENTER);
    assert_eq!(rig.calls(), [Call::After(ENTER_CHECK, Timer::Enter),]);

    // The pop-up is still open, but what will be inserted is settled.
    rig.popup(ENTER);
    rig.popup(Event::Enter { repeat: true });
    rig.popup(Event::InsertButton);
    rig.popup(Event::Edited("x".into()));
    assert_eq!(rig.calls(), []);
    rig.timer(Timer::Enter);
    assert_eq!(rig.calls(), [Call::After(ENTER_CHECK, Timer::Enter)]);

    rig.controller.platform.enter_down = false;
    rig.timer(Timer::Enter);
    assert_eq!(
        rig.calls(),
        [Call::Hide, Call::After(FOCUS_DELAY, Timer::Insert)]
    );
    rig.insert();
    assert_eq!(typed(&rig.calls()), "hello");
    assert!(!rig.is_open());
}

#[test]
fn escape_while_enter_is_held_cancels_the_insert_and_closes() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.enter_down = true;
    rig.popup(ENTER);
    rig.calls();

    rig.popup(Event::Escape);
    assert_eq!(rig.calls(), [saved("hello", Status::Completed), Call::Hide]);

    rig.controller.platform.enter_down = false;
    rig.timer(Timer::Enter);
    assert_eq!(rig.calls(), []);
}

#[test]
fn the_shortcut_focuses_a_pop_up_that_waits_for_enter() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.enter_down = true;
    rig.popup(ENTER);
    rig.calls();

    rig.open();

    assert_eq!(rig.calls(), [Call::Focus]);
}

#[test]
fn closing_without_words_also_waits_until_enter_is_let_go() {
    for open_microphone in [false, true] {
        let mut rig = if open_microphone {
            Rig::listening()
        } else {
            let mut rig = Rig::idle();
            rig.open();
            rig
        };
        rig.controller.platform.enter_down = true;
        rig.popup(ENTER);
        if open_microphone {
            rig.speech(SpeechEvent::Finished);
        }
        // Must not open the microphone after all.
        rig.key();
        let calls = rig.calls();
        assert!(rig.is_open());
        assert!(!starts_speech(&calls));
        assert!(!calls.contains(&Call::Hide));

        rig.controller.platform.enter_down = false;
        rig.timer(Timer::Enter);
        assert!(!rig.is_open());
        assert_eq!(rig.calls(), [Call::Hide]);
    }
}

#[test]
fn typing_waits_until_another_app_is_active() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.active = true;
    rig.popup(ENTER);
    rig.calls();

    rig.pass(FOCUS_DELAY);
    rig.timer(Timer::Insert);
    assert_eq!(rig.calls(), [Call::After(FOCUS_DELAY, Timer::Insert)]);

    rig.controller.platform.active = false;
    rig.pass(FOCUS_DELAY);
    rig.insert();
    assert_eq!(typed(&rig.calls()), "hello");
    assert!(!rig.is_open());
}

#[test]
fn an_app_that_never_becomes_active_brings_the_pop_up_back_after_a_second() {
    let mut rig = Rig::finished("hello");
    rig.controller.platform.active = true;
    rig.popup(ENTER);
    rig.calls();

    for _ in 0..19 {
        rig.pass(FOCUS_DELAY);
        rig.timer(Timer::Insert);
        assert_eq!(rig.calls(), [Call::After(FOCUS_DELAY, Timer::Insert)]);
    }
    rig.pass(FOCUS_DELAY);
    rig.timer(Timer::Insert);

    assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
    assert!(rig.notice_text().contains("did not come back"));
    assert_eq!(rig.shown_text(), "hello");
}

/// Inserting, up to where the first character is typed.
fn typing(text: &str) -> Rig {
    let mut rig = Rig::finished(text);
    rig.popup(ENTER);
    // The clipboard is left alone.
    assert_eq!(
        rig.calls(),
        [Call::Hide, Call::After(FOCUS_DELAY, Timer::Insert)]
    );
    rig
}

fn next_character() -> Call {
    Call::After(TYPE_DELAY, Timer::Type)
}

#[test]
fn inserting_types_the_text_on_one_line_and_leaves_the_clipboard_alone() {
    let mut rig = typing("a\nb");

    rig.timer(Timer::Insert);
    for _ in 0..3 {
        rig.timer(Timer::Type);
    }

    assert_eq!(
        rig.calls(),
        [
            Call::Type('a'),
            next_character(),
            Call::Type(' '),
            next_character(),
            Call::Type('b'),
            next_character(),
            saved("a\nb", Status::Completed),
            Call::Hide,
        ]
    );
    assert!(!rig.is_open());
}

#[test]
fn typing_stops_when_another_app_comes_to_the_front() {
    let mut rig = typing("hello");
    rig.timer(Timer::Insert);
    rig.calls();

    rig.controller.platform.front_app = Some(RunningApp(2));
    rig.timer(Timer::Type);

    assert_eq!(rig.calls(), [Call::Render, Call::BringBack]);
    assert!(rig.notice_text().contains("Typing stopped"));
    assert_eq!(rig.shown_text(), "hello");
    rig.timer(Timer::Type);
    assert_eq!(rig.calls(), []);
}

#[test]
fn typing_waits_while_a_modifier_is_held() {
    let mut rig = typing("a");
    rig.controller.platform.modifier_down = true;
    rig.timer(Timer::Insert);
    assert_eq!(rig.calls(), [next_character()]);

    rig.controller.platform.modifier_down = false;
    rig.timer(Timer::Type);
    assert_eq!(rig.calls(), [Call::Type('a'), next_character()]);
}

#[test]
fn keys_and_the_shortcut_do_not_disturb_typing() {
    let mut rig = typing("hello");
    rig.timer(Timer::Insert);
    rig.calls();

    rig.popup(ENTER);
    rig.popup(Event::Escape);
    rig.open();

    assert_eq!(rig.calls(), []);
}

#[test]
fn a_character_that_cannot_be_typed_brings_the_pop_up_back() {
    let mut rig = typing("hello");
    rig.controller.platform.typing_result = Err(TypingError);

    rig.timer(Timer::Insert);

    assert_eq!(
        rig.calls(),
        [Call::Type('h'), Call::Render, Call::BringBack]
    );
    assert!(rig.notice_text().contains("could not be typed"));
}

#[test]
fn closing_about_returns_the_keyboard_to_the_previous_app() {
    let mut rig = Rig::idle();
    rig.controller.open_about(rig.now);
    assert_eq!(rig.calls(), [Call::ShowAbout]);
    rig.controller.platform.active = true;

    rig.controller.about_closed();

    assert_eq!(rig.calls(), [Call::CloseAbout, Call::HideApp]);
}

#[test]
fn about_does_not_disturb_a_dictation() {
    let mut rig = Rig::listening();
    rig.controller.open_about(rig.now);
    rig.controller.platform.active = true;
    rig.controller.about_closed();
    assert_eq!(rig.calls(), [Call::ShowAbout, Call::CloseAbout]);
    assert!(rig.is_open());
}

fn shortcut(rig: &mut Rig) {
    rig.controller.shortcut_pressed(rig.now);
}

#[test]
fn the_shortcut_opens_a_dictation_then_finishes_and_inserts_it_from_any_app() {
    for focused in [true, false] {
        let mut rig = Rig::idle();
        shortcut(&mut rig);
        assert!(rig.is_open());
        rig.key();
        rig.started();
        rig.say("hello");
        rig.calls();

        rig.controller.platform.chat_focused = focused;
        shortcut(&mut rig);
        let calls = rig.calls();
        assert!(calls.contains(&Call::FinishSpeech) && !calls.contains(&Call::Show));
        assert_eq!(calls[0] == Call::Focus, !focused);
        rig.speech(SpeechEvent::Finished);
        rig.insert();

        assert_eq!(typed(&rig.calls()), "hello");
        assert!(!rig.is_open());
    }
}

#[test]
fn the_shortcut_inserts_a_finished_dictation_with_its_edits() {
    let mut rig = Rig::finished("hello");
    rig.popup(Event::Edited("hello, edited".into()));
    shortcut(&mut rig);
    rig.insert();
    assert_eq!(typed(&rig.calls()), "hello, edited");
}

#[test]
fn the_shortcut_closes_a_dictation_without_words() {
    let mut rig = Rig::listening();
    shortcut(&mut rig);
    rig.speech(SpeechEvent::Finished);
    assert!(!rig.is_open());
    assert_eq!(typed(&rig.calls()), "");
}

#[test]
fn the_shortcut_only_brings_forward_what_failed_or_has_no_text() {
    let mut broken = Rig::listening();
    broken.say("hello");
    broken.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
    let mut emptied = Rig::finished("hello");
    emptied.popup(Event::Edited(String::new()));
    for mut rig in [broken, emptied] {
        rig.calls();
        shortcut(&mut rig);
        assert_eq!(rig.calls(), [Call::Focus]);
    }
}

#[test]
fn the_shortcut_does_not_disturb_an_insert() {
    let mut rig = typing("hello");
    shortcut(&mut rig);
    rig.timer(Timer::Insert);
    rig.calls();
    shortcut(&mut rig);
    assert_eq!(rig.calls(), []);
}

#[test]
fn command_c_while_listening_copies_the_last_words_too() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.popup(Event::Copy { selection: None });
    assert!(!rig.calls().contains(&Call::Copy("hello".into())));

    rig.say("hello world");
    rig.speech(SpeechEvent::Finished);

    let calls = rig.calls();
    assert!(calls.contains(&Call::Copy("hello world".into())));
    assert_eq!(typed(&calls), "");
    assert!(!rig.is_open());
    assert_eq!(rig.history(), [("hello world".into(), Status::Completed)]);
}

// History

#[test]
fn each_dictation_has_one_entry_of_its_own() {
    let mut rig = Rig::finished("one");
    rig.popup(Event::Edited("one, edited".into()));
    rig.popup(Event::Escape);

    rig.open();
    rig.key();
    rig.started();
    rig.finish_with("two");
    rig.popup(Event::Escape);

    assert_eq!(
        rig.history(),
        [
            ("one, edited".into(), Status::Completed),
            ("two".into(), Status::Completed),
        ]
    );
}

#[test]
fn a_dictation_that_ends_without_words_leaves_no_entry() {
    let mut rig = Rig::listening();
    rig.say("uh");
    rig.pass(Duration::from_secs(1));
    rig.timer(Timer::Tick);
    rig.say("");
    rig.calls();

    rig.popup(Event::Escape);

    assert_eq!(rig.calls(), [Call::StopSpeech, Call::Discard, Call::Hide]);
    assert_eq!(rig.history(), []);
}

#[test]
fn text_typed_after_a_discard_is_saved_as_a_new_entry() {
    let mut rig = Rig::listening();
    rig.say("uh");
    rig.pass(Duration::from_secs(1));
    rig.timer(Timer::Tick);
    rig.say("");
    rig.speech(SpeechEvent::Failed(failure(FailureKind::Connection)));
    assert!(rig.calls().contains(&Call::Discard));

    rig.popup(Event::Edited("typed".into()));
    rig.popup(Event::Escape);

    assert_eq!(rig.history(), [("typed".into(), Status::Failed)]);
}

#[test]
fn a_history_failure_warns_and_the_dictation_goes_on() {
    let mut rig = Rig::listening();
    rig.say("hello");

    rig.controller.history_failed(&StoreError::UnknownVersion);

    assert!(matches!(rig.notice(), Some(Notice::Warning(_))));
    assert!(rig.notice_text().contains("History could not be updated"));
    assert_eq!(rig.shown_state(), State::Listening);
    assert_eq!(rig.shown_text(), "hello");
    rig.say("hello again");
    assert_eq!(rig.shown_text(), "hello again");
    assert!(rig.notice_text().contains("History could not be updated"));
}

#[test]
fn repeated_history_failures_are_shown_once() {
    let mut rig = Rig::listening();

    rig.controller.history_failed(&StoreError::UnknownVersion);
    let once = rig.notice();
    rig.controller.history_failed(&StoreError::UnknownVersion);

    assert_eq!(rig.notice(), once);
}

#[test]
fn a_history_failure_after_closing_is_shown_in_the_next_pop_up() {
    let mut rig = Rig::finished("hello");
    rig.popup(ENTER);
    rig.controller.history_failed(&StoreError::UnknownVersion);
    assert_eq!(rig.notice(), None);
    rig.insert();
    assert!(!rig.is_open());

    rig.open();

    assert!(rig.notice_text().contains("History could not be updated"));
}

// Quitting

#[test]
fn quitting_saves_the_dictation_before_waiting_for_storage() {
    let mut rig = Rig::listening();
    rig.say("hello");
    rig.calls();

    rig.controller.quit(rig.now);

    assert_eq!(
        rig.calls(),
        [
            Call::StopSpeech,
            saved("hello", Status::Canceled),
            Call::Hide,
            Call::Flush,
        ]
    );
}

#[test]
fn quitting_while_the_microphone_opens_stops_it_as_soon_as_it_is_open() {
    let mut rig = Rig::idle();
    rig.open();
    rig.key();
    rig.calls();

    rig.controller.quit(rig.now);
    assert_eq!(rig.calls(), [Call::Hide, Call::Flush]);
    rig.started();

    assert_eq!(rig.calls(), [Call::StopSpeech]);
    assert_eq!(rig.history(), []);
}

#[test]
fn quitting_during_an_insert_saves_the_text_as_completed() {
    let mut rig = Rig::finished("hello");
    rig.popup(ENTER);
    rig.calls();

    rig.controller.quit(rig.now);
    rig.timer(Timer::Insert);

    assert_eq!(
        rig.calls(),
        [saved("hello", Status::Completed), Call::Hide, Call::Flush]
    );
}

#[test]
fn quitting_with_nothing_open_still_waits_for_storage() {
    let mut rig = Rig::idle();

    rig.controller.quit(rig.now);

    assert_eq!(rig.calls(), [Call::Flush]);
}
