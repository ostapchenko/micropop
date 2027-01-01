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

use super::{OnEnd, Reading, Script, VoiceService};
use crate::languages::{base, code_of_macos};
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
        script: Script,
        on_end: OnEnd,
    ) -> Reading {
        let delegate = Delegate::new(on_end);
        // SAFETY: it takes nothing and returns a new object.
        let synthesizer = unsafe { AVSpeechSynthesizer::new() };
        // SAFETY: the synthesizer holds its delegate weakly, and `Voice` keeps both.
        unsafe { synthesizer.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        let text = NSString::from_str(&script.text);
        // SAFETY: the text is a valid string.
        let utterance = unsafe { AVSpeechUtterance::speechUtteranceWithString(&text) };
        // SAFETY: the voice is a valid object, or none for the usual one.
        unsafe { utterance.setVoice(voice(&script.language).as_deref()) };
        // SAFETY: the utterance is new, and so was never read before.
        unsafe { synthesizer.speakUtterance(&utterance) };
        Reading::new(Voice {
            synthesizer,
            _delegate: delegate,
        })
    }
}

/// The best voice for a language. Among equals, the one macOS would use.
fn voice(language: &str) -> Option<Retained<AVSpeechSynthesisVoice>> {
    let wanted = code_of_macos(language);
    // SAFETY: it only reads which language macOS uses.
    let own = unsafe { AVSpeechSynthesisVoice::currentLanguageCode() }.to_string();
    let region = if base(&own) == base(wanted) {
        own
    } else {
        wanted.to_owned()
    };
    let region = NSString::from_str(&region);
    // SAFETY: it only looks up an installed voice.
    let usual = unsafe { AVSpeechSynthesisVoice::voiceWithLanguage(Some(&region)) };
    // SAFETY: as above, for all of them.
    let best = unsafe { AVSpeechSynthesisVoice::speechVoices() }
        .iter()
        .filter(|voice| base(&language_of(voice)) == base(wanted))
        .max_by_key(|voice| quality(voice));
    match (usual, best) {
        (Some(usual), Some(best)) if quality(&best) > quality(&usual) => Some(best),
        (Some(usual), _) => Some(usual),
        (None, best) => best,
    }
}

fn language_of(voice: &AVSpeechSynthesisVoice) -> String {
    // SAFETY: it only reads what the voice is.
    unsafe { voice.language() }.to_string()
}

fn quality(voice: &AVSpeechSynthesisVoice) -> isize {
    // SAFETY: as above.
    unsafe { voice.quality() }.0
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
