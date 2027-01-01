//! The voices of macOS.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send};
use objc2_avf_audio::{
    AVSpeechBoundary, AVSpeechSynthesisVoice, AVSpeechSynthesizer, AVSpeechSynthesizerDelegate,
    AVSpeechUtterance,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use tokio::runtime::Handle;

use super::{OnEnd, Reading, VoiceService};
use crate::languages::base;
use crate::secrets::ApiKey;

/// Reads with the voices that come with macOS.
pub(super) struct MacVoice;

impl VoiceService for MacVoice {
    fn id(&self) -> &'static str {
        "macos"
    }

    fn name(&self) -> &'static str {
        "macOS"
    }

    fn help(&self) -> &'static str {
        "Free, and the text stays on your Mac. You can download better voices, and more \
         languages, under Accessibility in System Settings."
    }

    fn account(&self) -> Option<String> {
        None
    }

    fn speaks(&self, language: &str) -> bool {
        voice(language).is_some()
    }

    fn read(
        &self,
        _mtm: MainThreadMarker,
        _rt: &Handle,
        _key: ApiKey,
        text: String,
        language: &str,
        on_end: OnEnd,
    ) -> Reading {
        let delegate = Delegate::new(on_end);
        // SAFETY: the synthesizer holds its delegate weakly, and `Voice` keeps both. The text
        // and the voice are valid objects.
        let synthesizer = unsafe {
            let synthesizer = AVSpeechSynthesizer::new();
            synthesizer.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            let utterance =
                AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(&text));
            utterance.setVoice(voice(language).as_deref());
            synthesizer.speakUtterance(&utterance);
            synthesizer
        };
        Reading::new(Voice {
            synthesizer,
            _delegate: delegate,
        })
    }
}

/// The best voice for a language. Among equals, the one macOS would use.
fn voice(language: &str) -> Option<Retained<AVSpeechSynthesisVoice>> {
    let wanted = code_of_macos(language);
    // SAFETY: these methods only look up installed voices and read what they are.
    unsafe {
        let own = AVSpeechSynthesisVoice::currentLanguageCode().to_string();
        let region = if base(&own) == base(wanted) {
            own
        } else {
            wanted.to_owned()
        };
        let usual = AVSpeechSynthesisVoice::voiceWithLanguage(Some(&NSString::from_str(&region)));
        let best = AVSpeechSynthesisVoice::speechVoices()
            .iter()
            .filter(|voice| base(&voice.language().to_string()) == base(wanted))
            .max_by_key(|voice| voice.quality().0);
        match (usual, best) {
            (Some(usual), Some(best)) if best.quality().0 > usual.quality().0 => Some(best),
            (Some(usual), _) => Some(usual),
            (None, best) => best,
        }
    }
}

/// What macOS calls a language, where that differs.
fn code_of_macos(language: &str) -> &str {
    match base(language) {
        "no" | "nn" => "nb",
        "tl" => "fil",
        _ => language,
    }
}

struct Voice {
    synthesizer: Retained<AVSpeechSynthesizer>,
    _delegate: Retained<Delegate>,
}

impl Drop for Voice {
    fn drop(&mut self) {
        // SAFETY: the method takes a constant and only stops what is being said.
        unsafe {
            self.synthesizer
                .stopSpeakingAtBoundary(AVSpeechBoundary::Immediate);
        }
    }
}

define_class!(
    // SAFETY: NSObject puts no requirements on subclasses, and Delegate does not implement Drop.
    #[unsafe(super(NSObject))]
    #[ivars = OnEnd]
    struct Delegate;

    // SAFETY: NSObjectProtocol has no requirements beyond what NSObject provides.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method signature matches that of AVSpeechSynthesizerDelegate.
    unsafe impl AVSpeechSynthesizerDelegate for Delegate {
        #[unsafe(method(speechSynthesizer:didFinishSpeechUtterance:))]
        fn finished(&self, _synthesizer: &AVSpeechSynthesizer, _utterance: &AVSpeechUtterance) {
            (self.ivars())(Ok(()));
        }
    }
);

impl Delegate {
    fn new(on_end: OnEnd) -> Retained<Self> {
        let this = Self::alloc().set_ivars(on_end);
        // SAFETY: NSObject's `init` takes no arguments and returns the initialised object.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_speaks_the_language_asked_for() {
        // Comes with every macOS.
        let voice = voice("en").unwrap();
        // SAFETY: the method only reads the language.
        let language = unsafe { voice.language() }.to_string();
        assert_eq!(base(&language), "en");
        assert!(!MacVoice.speaks("tlh"));
    }
}
