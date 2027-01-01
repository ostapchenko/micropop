//! Assembles the phrases from a speech-to-text session into one text.

use crate::debug::debug_name_only;

/// The text of one speech session.
#[derive(Default)]
pub struct Transcript {
    committed: String,
    interim: String,
}

debug_name_only!(Transcript);

impl Transcript {
    /// Replaces the phrase that is still changing.
    pub fn interim(&mut self, text: &str) {
        text.clone_into(&mut self.interim);
    }

    /// Adds a finished phrase, which replaces the changing one.
    pub fn commit(&mut self, text: &str) {
        join(&mut self.committed, text);
        self.interim.clear();
    }

    /// Takes the changing phrase as it is, because no more will come of it.
    pub fn settle(&mut self) {
        let interim = std::mem::take(&mut self.interim);
        join(&mut self.committed, &interim);
    }

    /// The finished phrases followed by the changing one.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = self.committed.clone();
        join(&mut text, &self.interim);
        text
    }
}

/// Appends `phrase`, with a space where the writing system wants one.
pub(crate) fn join(text: &mut String, phrase: &str) {
    if let (Some(last), Some(first)) = (text.chars().next_back(), phrase.chars().next())
        && !(takes_no_space(last) || takes_no_space(first) || closes(first))
    {
        text.push(' ');
    }
    text.push_str(phrase);
}

/// Whitespace, or a character of a script written without spaces between words.
fn takes_no_space(c: char) -> bool {
    c.is_whitespace()
        || matches!(c,
            '\u{0E00}'..='\u{0E7F}' // Thai
            | '\u{2E80}'..='\u{2FDF}' // Han radicals
            | '\u{3000}'..='\u{30FF}' // CJK punctuation, Hiragana, Katakana
            | '\u{31F0}'..='\u{31FF}' // Katakana extensions
            | '\u{3400}'..='\u{4DBF}' // Han extension A
            | '\u{4E00}'..='\u{9FFF}' // Han
            | '\u{F900}'..='\u{FAFF}' // Han compatibility
            | '\u{FF00}'..='\u{FF9F}' // full-width forms and half-width Katakana
            | '\u{1B000}'..='\u{1B16F}' // Kana supplements
            | '\u{20000}'..='\u{3FFFF}' // Han extensions B onwards
        )
}

/// Punctuation that belongs to the word before it.
fn closes(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | ';' | ':' | '!' | '?' | '…' | ')' | ']' | '}' | '”' | '’' | '»'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn committed(phrases: &[&str]) -> String {
        let mut transcript = Transcript::default();
        for phrase in phrases {
            transcript.commit(phrase);
        }
        transcript.text()
    }

    #[test]
    fn interim_phrases_replace_each_other_until_committed() {
        let mut transcript = Transcript::default();
        transcript.commit("Hello");
        transcript.interim("wor");
        transcript.interim("world");
        assert_eq!(transcript.text(), "Hello world");

        transcript.commit("world.");
        assert_eq!(transcript.text(), "Hello world.");
    }

    #[test]
    fn chinese_japanese_and_thai_are_joined_without_spaces() {
        assert_eq!(committed(&["你好", "世界"]), "你好世界");
        assert_eq!(committed(&["こんにちは", "せかい"]), "こんにちはせかい");
        assert_eq!(committed(&["コンピュータ", "ゲーム"]), "コンピュータゲーム");
        assert_eq!(committed(&["สวัสดี", "ครับ"]), "สวัสดีครับ");
    }

    #[test]
    fn one_adjoining_character_without_spaces_is_enough() {
        assert_eq!(committed(&["hello", "世界"]), "hello世界");
        assert_eq!(committed(&["世界", "hello"]), "世界hello");
    }

    #[test]
    fn full_width_punctuation_is_followed_by_no_space() {
        assert_eq!(committed(&["你好。", "再见"]), "你好。再见");
        assert_eq!(committed(&["はい、", "OK"]), "はい、OK");
        assert_eq!(committed(&["好！", "OK"]), "好！OK");
    }

    #[test]
    fn korean_keeps_its_spaces() {
        assert_eq!(committed(&["안녕하세요", "세계"]), "안녕하세요 세계");
    }

    #[test]
    fn empty_phrases_add_nothing() {
        assert_eq!(committed(&["", "Hello", "", "there", ""]), "Hello there");

        let mut transcript = Transcript::default();
        transcript.commit("Hello");
        transcript.interim("");
        assert_eq!(transcript.text(), "Hello");
    }

    #[test]
    fn closing_punctuation_attaches_without_a_space() {
        assert_eq!(committed(&["Hello", ",", "there"]), "Hello, there");
        for mark in [".", "!", "?", ";", ":", "…", ")", "”"] {
            assert_eq!(committed(&["Hello", mark]), format!("Hello{mark}"));
        }
    }

    #[test]
    fn whitespace_already_there_is_not_doubled() {
        assert_eq!(committed(&["Hello\n", "there"]), "Hello\nthere");
        assert_eq!(committed(&["Hello", " there"]), "Hello there");
    }
}
