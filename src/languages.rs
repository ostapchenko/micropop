//! The languages to translate between, and what language a text is in.

#[expect(
    deprecated,
    reason = "its successor is in a framework that would need another package"
)]
use objc2_foundation::NSLinguisticTagger;
use objc2_foundation::NSString;

use crate::services::Choice;

const fn language(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

/// What can be translated between.
pub const LANGUAGES: &[Choice] = &[
    language("af", "Afrikaans"),
    language("sq", "Albanian"),
    language("ar", "Arabic"),
    language("hy", "Armenian"),
    language("az", "Azerbaijani"),
    language("be", "Belarusian"),
    language("bn", "Bengali"),
    language("bs", "Bosnian"),
    language("bg", "Bulgarian"),
    language("ca", "Catalan"),
    language("zh-CN", "Chinese (Simplified)"),
    language("zh-TW", "Chinese (Traditional)"),
    language("hr", "Croatian"),
    language("cs", "Czech"),
    language("da", "Danish"),
    language("nl", "Dutch"),
    language("en", "English"),
    language("et", "Estonian"),
    language("fi", "Finnish"),
    language("fr", "French"),
    language("gl", "Galician"),
    language("ka", "Georgian"),
    language("de", "German"),
    language("el", "Greek"),
    language("gu", "Gujarati"),
    language("he", "Hebrew"),
    language("hi", "Hindi"),
    language("hu", "Hungarian"),
    language("is", "Icelandic"),
    language("id", "Indonesian"),
    language("ga", "Irish"),
    language("it", "Italian"),
    language("ja", "Japanese"),
    language("kn", "Kannada"),
    language("kk", "Kazakh"),
    language("ko", "Korean"),
    language("lv", "Latvian"),
    language("lt", "Lithuanian"),
    language("mk", "Macedonian"),
    language("ms", "Malay"),
    language("mr", "Marathi"),
    language("no", "Norwegian"),
    language("fa", "Persian"),
    language("pl", "Polish"),
    language("pt", "Portuguese"),
    language("ro", "Romanian"),
    language("ru", "Russian"),
    language("sr", "Serbian"),
    language("sk", "Slovak"),
    language("sl", "Slovenian"),
    language("es", "Spanish"),
    language("sw", "Swahili"),
    language("sv", "Swedish"),
    language("tl", "Tagalog"),
    language("ta", "Tamil"),
    language("te", "Telugu"),
    language("th", "Thai"),
    language("tr", "Turkish"),
    language("uk", "Ukrainian"),
    language("ur", "Urdu"),
    language("uz", "Uzbek"),
    language("vi", "Vietnamese"),
];

/// The language with this code, if it can be translated.
#[must_use]
pub fn known(code: &str) -> Option<Choice> {
    LANGUAGES.iter().find(|known| known.value == code).copied()
}

/// What a language is called on screen and by the AI.
#[must_use]
pub fn name(code: &str) -> &str {
    known(code).map_or(code, |known| known.label)
}

/// Which of [`LANGUAGES`] most of this text is in, if that is clear.
#[must_use]
pub fn recognize(text: &str) -> Option<&'static str> {
    let code = detect(text)?;
    let wanted = match code.as_str() {
        "zh-Hant" => "zh-TW",
        "nb" | "nn" => "no",
        other => base(other),
    };
    let mut languages = LANGUAGES.iter();
    let found = languages.find(|known| known.value == wanted || base(known.value) == wanted);
    found.map(|known| known.value)
}

/// The language of a code such as `en-GB`, without its region.
#[must_use]
pub fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// What macOS calls a language, where that differs.
#[must_use]
pub fn code_of_macos(language: &str) -> &str {
    match base(language) {
        "no" | "nn" => "nb",
        "tl" => "fil",
        _ => language,
    }
}

/// The language most of this text is in, found out on this Mac. `None` if it is not clear, as
/// with numbers.
#[must_use]
pub fn detect(text: &str) -> Option<String> {
    #[expect(deprecated, reason = "as above")]
    let found = NSLinguisticTagger::dominantLanguageForString(&NSString::from_str(text))?;
    let found = found.to_string();
    (found != "und").then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_of_a_sentence_is_found() {
        let found = |text| detect(text).as_deref().map(base).map(str::to_owned);
        assert_eq!(
            found("Where is the nearest station?").as_deref(),
            Some("en")
        );
        assert_eq!(found("Де найближча станція метро?").as_deref(), Some("uk"));
        assert_eq!(found("Wo ist der nächste Bahnhof?").as_deref(), Some("de"));
        assert_eq!(found("123"), None);
    }

    #[test]
    fn what_macos_recognizes_is_matched_to_a_language_that_can_be_translated() {
        assert_eq!(recognize("Hvor er den nærmeste stasjonen?"), Some("no"));
        assert_eq!(recognize("最近的車站在哪裡？"), Some("zh-TW"));
        assert_eq!(recognize("最近的车站在哪里？"), Some("zh-CN"));
        assert_eq!(name("uk"), "Ukrainian");
    }
}
