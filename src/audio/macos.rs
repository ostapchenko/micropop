//! The speech recognition of macOS, which works on this Mac. `macos/speech.swift` talks to it.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;

use futures_util::future::{BoxFuture, FutureExt};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

use crate::audio::{AudioEvent, AudioService, Input, Running};
use crate::languages::{base, code_of_macos};
use crate::secrets::ApiKey;
use crate::services::{Choice, Failure, FailureKind, ModeText, OptionKind, OptionSpec};
use crate::settings::OptionValues;

/// 20 s of 50 ms chunks. They only wait until the session's task takes them.
const INPUT_CAPACITY: usize = 400;
const MAX_LANGUAGES: usize = 3;

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const LANGUAGE: OptionSpec = OptionSpec {
    id: "languages",
    label: "Languages",
    kind: OptionKind::UpTo {
        max: MAX_LANGUAGES,
        none: ModeText {
            label: "Same as macOS",
            help: "Recognizes the language of your Mac.",
        },
        together: None,
        one_at_a_time: ModeText {
            label: "One at a time, up to 3",
            help: "Only the language shown in the dictation pop-up is recognized. Switch it \
                   there; your last choice is remembered.",
        },
    },
    choices: LANGUAGES,
    help: "",
};

const LANGUAGES: &[Choice] = &[
    choice("ar", "Arabic"),
    choice("ca", "Catalan"),
    choice("zh-HK", "Chinese (Cantonese)"),
    choice("zh-CN", "Chinese (Mandarin)"),
    choice("zh-TW", "Chinese (Taiwan)"),
    choice("hr", "Croatian"),
    choice("cs", "Czech"),
    choice("da", "Danish"),
    choice("nl", "Dutch"),
    choice("en", "English"),
    choice("fi", "Finnish"),
    choice("fr", "French"),
    choice("de", "German"),
    choice("el", "Greek"),
    choice("he", "Hebrew"),
    choice("hi", "Hindi"),
    choice("hu", "Hungarian"),
    choice("id", "Indonesian"),
    choice("it", "Italian"),
    choice("ja", "Japanese"),
    choice("ko", "Korean"),
    choice("ms", "Malay"),
    choice("no", "Norwegian"),
    choice("pl", "Polish"),
    choice("pt", "Portuguese"),
    choice("ro", "Romanian"),
    choice("ru", "Russian"),
    choice("sk", "Slovak"),
    choice("es", "Spanish"),
    choice("sv", "Swedish"),
    choice("th", "Thai"),
    choice("tr", "Turkish"),
    choice("uk", "Ukrainian"),
    choice("vi", "Vietnamese"),
];

/// Recognizes speech with macOS.
pub(super) struct MacSpeech;

impl AudioService for MacSpeech {
    fn id(&self) -> &'static str {
        "macos"
    }

    fn name(&self) -> &'static str {
        "macOS"
    }

    fn help(&self) -> &'static str {
        "Free, and your voice stays on your Mac. macOS downloads a language the first time you \
         use it."
    }

    fn needs_key(&self) -> bool {
        false
    }

    fn options(&self) -> &'static [OptionSpec] {
        &[LANGUAGE]
    }

    fn listening_for(&self, options: &OptionValues, languages: &[String]) -> OptionValues {
        let known = |language: &String| LANGUAGES.iter().find(|one| one.value == language);
        let wanted: Vec<_> = languages.iter().filter_map(known).collect();
        // Only one can be recognized, and the one in use is the likeliest.
        let used = LANGUAGE.chosen(options);
        let language = used
            .first()
            .filter(|used| wanted.contains(used))
            .or(wanted.first().copied());
        let mut options = options.clone();
        options.remove(&LANGUAGE.active_id());
        if let Some(language) = language {
            options.insert(LANGUAGE.id.into(), vec![language.value.into()]);
        }
        options
    }

    fn check_key(&self, _key: ApiKey) -> BoxFuture<'static, Result<(), Failure>> {
        async { Ok(()) }.boxed()
    }

    fn start(
        &self,
        rt: &Handle,
        _key: ApiKey,
        options: &OptionValues,
        on_event: Box<dyn Fn(AudioEvent) + Send>,
    ) -> Running {
        let language = language(options);
        let (input, queued) = mpsc::channel(INPUT_CAPACITY);
        let (cancel, cancelled) = oneshot::channel();
        rt.spawn(async move {
            // Leaving this cancels the session.
            let (session, reports) = Session::start(language);
            tokio::select! {
                // Cancellation first, so that a cancelled session reports nothing more.
                biased;
                _ = cancelled => {}
                () = transcribe(&session, queued, reports, on_event) => {}
            }
        });
        Running::new(input, cancel)
    }
}

/// What macOS calls the language to listen for; empty for that of this Mac.
fn language(options: &OptionValues) -> &'static str {
    let chosen = LANGUAGE.chosen(options);
    chosen.first().map_or("", |language| match language.value {
        regional if base(regional) != regional => regional,
        other => code_of_macos(other),
    })
}

/// Hands over the audio and reports the results until the session is over.
async fn transcribe(
    session: &Session,
    mut input: mpsc::Receiver<Input>,
    mut reports: mpsc::UnboundedReceiver<Report>,
    on_event: Box<dyn Fn(AudioEvent) + Send>,
) {
    let mut finishing = false;
    loop {
        tokio::select! {
            report = reports.recv() => {
                let event = report.map_or_else(|| AudioEvent::Failed(broken()), event);
                let over = matches!(event, AudioEvent::Finished | AudioEvent::Failed(_));
                on_event(event);
                if over {
                    return;
                }
            }
            audio = input.recv(), if !finishing => {
                if let Some(Input::Audio(samples)) = audio {
                    session.feed(&samples);
                } else {
                    session.finish();
                    finishing = true;
                }
            }
        }
    }
}

/// What the Swift side reports, by the numbers it has for that, and the text that comes with it.
#[derive(Debug, PartialEq, Eq)]
struct Report(i32, String);

fn event(Report(kind, text): Report) -> AudioEvent {
    let failed = |kind, message| AudioEvent::Failed(Failure { kind, message });
    match kind {
        0 => AudioEvent::Ready,
        1 => AudioEvent::Interim(text),
        2 => AudioEvent::Final(text),
        3 => AudioEvent::Finished,
        4 => failed(
            FailureKind::Service,
            format!("macOS is downloading {text}. Try again in a few minutes."),
        ),
        5 => failed(
            FailureKind::Connection,
            format!(
                "macOS could not download {text}, and is trying again. Check your internet \
                 connection."
            ),
        ),
        6 => failed(
            FailureKind::Service,
            format!("macOS can't recognize {text}. Choose another language in Settings > Audio."),
        ),
        _ => AudioEvent::Failed(broken()),
    }
}

fn broken() -> Failure {
    Failure {
        kind: FailureKind::Service,
        message: "The speech recognition of macOS stopped working. Try again.".into(),
    }
}

type Reports = mpsc::UnboundedSender<Report>;

// SAFETY: `macos/speech.swift` defines these functions with the same types.
unsafe extern "C" {
    fn micropop_speech_start(
        language: *const c_char,
        context: *mut c_void,
        report: extern "C" fn(*mut c_void, i32, *const c_char),
        release: extern "C" fn(*mut c_void),
    ) -> NonNull<c_void>;
    fn micropop_speech_feed(session: NonNull<c_void>, samples: *const i16, count: isize);
    fn micropop_speech_finish(session: NonNull<c_void>);
    fn micropop_speech_cancel(session: NonNull<c_void>);
}

/// A session on the Swift side. Dropping it cancels it.
struct Session(NonNull<c_void>);

// SAFETY: the object behind it is `Sendable` in Swift, and so may be used from any thread.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl Session {
    fn start(language: &str) -> (Self, mpsc::UnboundedReceiver<Report>) {
        let (sender, reports) = mpsc::unbounded_channel();
        // Never fails: the codes contain no zero.
        let language = CString::new(language).unwrap_or_default();
        let context = Box::into_raw(Box::new(sender)).cast();
        // SAFETY: the language is copied before this returns. The context is a boxed `Reports`,
        // as both functions expect, and `release` is called once, after the last report.
        let session = unsafe { micropop_speech_start(language.as_ptr(), context, report, release) };
        (Self(session), reports)
    }

    fn feed(&self, samples: &[i16]) {
        // SAFETY: the session is alive, and the samples are copied before this returns.
        unsafe {
            micropop_speech_feed(self.0, samples.as_ptr(), samples.len().cast_signed());
        }
    }

    fn finish(&self) {
        // SAFETY: the session is alive.
        unsafe { micropop_speech_finish(self.0) };
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session is alive, and nothing uses it after this.
        unsafe { micropop_speech_cancel(self.0) };
    }
}

extern "C" fn report(context: *mut c_void, kind: i32, text: *const c_char) {
    // SAFETY: the context is the `Reports` that `start` boxed, not released yet. The text is a
    // string that ends with zero and lives during the call.
    let (reports, text) = unsafe { (&*context.cast::<Reports>(), CStr::from_ptr(text)) };
    // Fails only once nobody listens any more.
    let _ = reports.send(Report(kind, text.to_string_lossy().into_owned()));
}

extern "C" fn release(context: *mut c_void) {
    // SAFETY: the context is what `start` boxed, and Swift lets go of it once.
    drop(unsafe { Box::from_raw(context.cast::<Reports>()) });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn using(language: &str) -> OptionValues {
        OptionValues::from([("languages".into(), vec![language.into()])])
    }

    #[test]
    fn the_language_goes_by_the_name_macos_has_for_it() {
        for (chosen, wanted) in [("es", "es"), ("no", "nb"), ("zh-HK", "zh-HK"), ("xx", "")] {
            assert_eq!(language(&using(chosen)), wanted);
        }
        assert_eq!(language(&OptionValues::new()), "", "that of this Mac");
    }

    #[test]
    fn of_several_wanted_languages_the_one_in_use_is_heard() {
        let heard = |options: &OptionValues, languages: &[&str]| {
            let languages: Vec<_> = languages.iter().map(ToString::to_string).collect();
            language(&MacSpeech.listening_for(options, &languages))
        };
        assert_eq!(heard(&using("es"), &["en", "es"]), "es");
        assert_eq!(heard(&using("de"), &["en", "es"]), "en");
        assert_eq!(
            heard(&using("de"), &["ka", "es"]),
            "es",
            "Georgian is unknown"
        );
        assert_eq!(heard(&using("de"), &["ka"]), "de");
    }

    #[test]
    fn a_language_that_is_not_there_yet_ends_the_session_and_is_named() {
        for kind in [4, 5, 6] {
            let AudioEvent::Failed(failure) = event(Report(kind, "Spanish".into())) else {
                panic!("the session goes on after {kind}");
            };
            assert!(failure.message.contains("Spanish"), "{}", failure.message);
        }
    }
}
