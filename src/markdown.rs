//! Reads Markdown, which answers are written in, with the parser of macOS.

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSAttributedStringMarkdownParsingFailurePolicy,
    NSAttributedStringMarkdownParsingOptions, NSDictionary, NSInlinePresentationIntent,
    NSInlinePresentationIntentAttributeName, NSInteger, NSNumber, NSPresentationIntent,
    NSPresentationIntentAttributeName, NSPresentationIntentKind, NSRange, NSString, NSURL,
    ns_string,
};

/// A part of a text that stands by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) kind: Kind,
    /// How many lists it is in.
    pub(crate) depth: usize,
    /// What comes before the first block of a list item, such as `•` or `2.`.
    pub(crate) marker: Option<String>,
    /// Identifies the outermost quote it is in.
    pub(crate) quote: Option<NSInteger>,
    pub(crate) pieces: Vec<Piece>,
}

/// What a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Paragraph,
    /// A heading of this level, 1 being the highest.
    Heading(NSInteger),
    Code,
    /// A line across the text.
    Rule,
    Cell(Cell),
}

/// Where a cell is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
    /// Identifies the table.
    pub(crate) table: NSInteger,
    pub(crate) columns: usize,
    /// The place of its row; 0 is the header.
    pub(crate) row: NSInteger,
    pub(crate) column: NSInteger,
}

/// Text in one style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a style that goes with any other"
)]
pub(crate) struct Piece {
    pub(crate) text: String,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) code: bool,
    pub(crate) struck: bool,
    /// Where it leads.
    pub(crate) link: Option<String>,
}

/// The blocks of a text. Markdown that is not finished yet is understood as far as it goes.
pub(crate) fn parse(text: &str) -> Vec<Block> {
    let options = NSAttributedStringMarkdownParsingOptions::new();
    options.setFailurePolicy(
        NSAttributedStringMarkdownParsingFailurePolicy::ReturnPartiallyParsedIfPossible,
    );
    let parsed = NSAttributedString::initWithMarkdownString_options_baseURL_error(
        NSAttributedString::alloc(),
        &NSString::from_str(text),
        Some(&options),
        None,
    );
    let Ok(parsed) = parsed else {
        return vec![unstyled(text)];
    };
    let mut reader = Reader::default();
    let whole = parsed.string();
    let mut place = 0;
    while place < parsed.length() {
        let mut range = NSRange::new(place, 0);
        // SAFETY: `place` is within the text, and `range` a valid place for the result.
        let attributes = unsafe { parsed.attributesAtIndex_effectiveRange(place, &raw mut range) };
        let words = whole.substringWithRange(range).to_string();
        reader.read(words, &attributes);
        place = range.end().max(place + 1);
    }
    reader.finish()
}

/// The words of a text without any marks, as they are to be copied or typed.
#[must_use]
pub fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut before: Option<Block> = None;
    for block in parse(text) {
        if let Some(before) = &before {
            plain += gap(before, &block);
        }
        if !matches!(block.kind, Kind::Cell(_)) {
            plain += &"  ".repeat(block.depth.saturating_sub(1));
        }
        if let Some(marker) = &block.marker {
            plain += marker;
            plain.push(' ');
        }
        for piece in &block.pieces {
            plain += &piece.text;
            if let Some(link) = &piece.link
                && *link != piece.text
                && link.strip_prefix("mailto:") != Some(&piece.text)
            {
                plain.extend([" (", link, ")"]);
            }
        }
        before = Some(block);
    }
    plain
}

/// What is between two blocks.
fn gap(before: &Block, after: &Block) -> &'static str {
    match (before.kind, after.kind) {
        (Kind::Cell(one), Kind::Cell(other)) if one.table == other.table => {
            if one.row == other.row { "\t" } else { "\n" }
        }
        _ if before.depth > 0 && after.depth > 0 => "\n",
        _ => "\n\n",
    }
}

fn unstyled(text: &str) -> Block {
    Block {
        kind: Kind::Paragraph,
        depth: 0,
        marker: None,
        quote: None,
        pieces: vec![Piece {
            text: text.into(),
            ..Piece::default()
        }],
    }
}

/// Puts the runs of a parsed text together to blocks.
#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    /// Identifies the last block.
    last: Option<NSInteger>,
    /// The list items whose marker has been given.
    marked: Vec<NSInteger>,
}

impl Reader {
    fn read(&mut self, words: String, attributes: &NSDictionary<NSAttributedStringKey, AnyObject>) {
        // SAFETY: the constants are immutable strings that Foundation provides.
        let (block_key, inline_key) = unsafe {
            (
                NSPresentationIntentAttributeName,
                NSInlinePresentationIntentAttributeName,
            )
        };
        let intent = attributes
            .objectForKey(block_key)
            .and_then(|value| value.downcast::<NSPresentationIntent>().ok());
        let id = intent.as_ref().map(|intent| intent.identity());
        if id.is_none() || id != self.last || self.blocks.is_empty() {
            let block = self.block(intent);
            self.blocks.push(block);
            self.last = id;
        }
        let inline = attributes
            .objectForKey(inline_key)
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .map_or(NSInlinePresentationIntent::empty(), |number| {
                NSInlinePresentationIntent(number.as_usize())
            });
        let breaks = NSInlinePresentationIntent::SoftBreak | NSInlinePresentationIntent::LineBreak;
        let link = attributes
            .objectForKey(ns_string!("NSLink"))
            .and_then(|value| value.downcast::<NSURL>().ok())
            .and_then(|url| url.absoluteString())
            .map(|url| url.to_string());
        let piece = Piece {
            // A line that ends is meant to, in messages above all.
            text: if inline.intersects(breaks) {
                "\n".into()
            } else {
                words
            },
            bold: inline.contains(NSInlinePresentationIntent::StronglyEmphasized),
            italic: inline.contains(NSInlinePresentationIntent::Emphasized),
            code: inline.contains(NSInlinePresentationIntent::Code),
            struck: inline.contains(NSInlinePresentationIntent::Strikethrough),
            link,
        };
        if let Some(block) = self.blocks.last_mut() {
            block.pieces.push(piece);
        }
    }

    /// An empty block that is what this intent, and the ones around it, say.
    fn block(&mut self, intent: Option<Retained<NSPresentationIntent>>) -> Block {
        let mut block = Block {
            pieces: Vec::new(),
            ..unstyled("")
        };
        let mut item: Option<(NSInteger, NSInteger)> = None;
        let mut row = 0;
        let mut column = 0;
        let mut around = intent;
        while let Some(intent) = around {
            match intent.intentKind() {
                NSPresentationIntentKind::Header => {
                    block.kind = Kind::Heading(intent.headerLevel());
                }
                NSPresentationIntentKind::CodeBlock => block.kind = Kind::Code,
                NSPresentationIntentKind::ThematicBreak => block.kind = Kind::Rule,
                NSPresentationIntentKind::BlockQuote => block.quote = Some(intent.identity()),
                NSPresentationIntentKind::ListItem => {
                    block.depth += 1;
                    item.get_or_insert((intent.identity(), intent.ordinal()));
                }
                kind @ (NSPresentationIntentKind::OrderedList
                | NSPresentationIntentKind::UnorderedList) => {
                    // The innermost list decides, which is the one met first.
                    if let Some((id, ordinal)) = item
                        && block.depth == 1
                        && !self.marked.contains(&id)
                    {
                        self.marked.push(id);
                        block.marker = Some(if kind == NSPresentationIntentKind::OrderedList {
                            format!("{ordinal}.")
                        } else {
                            "•".into()
                        });
                    }
                }
                NSPresentationIntentKind::TableCell => column = intent.column(),
                NSPresentationIntentKind::TableRow => row = intent.row(),
                NSPresentationIntentKind::Table => {
                    block.kind = Kind::Cell(Cell {
                        table: intent.identity(),
                        columns: usize::try_from(intent.columnCount()).unwrap_or(1),
                        row,
                        column,
                    });
                }
                // The others say nothing more.
                _ => {}
            }
            around = intent.parentIntent();
        }
        block
    }

    fn finish(mut self) -> Vec<Block> {
        for block in &mut self.blocks {
            if block.kind == Kind::Rule {
                block.pieces.clear();
            }
            // A code block ends with a line break, which would show as an empty line.
            if block.kind == Kind::Code
                && let Some(last) = block.pieces.last_mut()
            {
                last.text.truncate(last.text.trim_end_matches('\n').len());
            }
        }
        self.blocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Kind> {
        parse(text).iter().map(|block| block.kind).collect()
    }

    fn words(block: &Block) -> String {
        block.pieces.iter().map(|piece| &*piece.text).collect()
    }

    #[test]
    fn a_code_block_is_kept_as_it_is_and_its_fence_is_gone() {
        let text = "Run:\n\n```bash\ngit remote -v\n  ls *.rs # `all`\n```\n\nDone.";
        let blocks = parse(text);
        let all = [Kind::Paragraph, Kind::Code, Kind::Paragraph];
        assert_eq!(kinds(text), all);
        assert_eq!(words(&blocks[1]), "git remote -v\n  ls *.rs # `all`");
        assert_eq!(
            plain(text),
            "Run:\n\ngit remote -v\n  ls *.rs # `all`\n\nDone."
        );
    }

    #[test]
    fn a_code_block_that_is_still_arriving_is_one_already() {
        assert_eq!(kinds("```bash\ngit rem"), [Kind::Code]);
        assert_eq!(plain("```bash\ngit rem"), "git rem");
    }

    #[test]
    fn styles_are_found_and_left_out_of_plain_text() {
        let text = "Use **bold**, *italic*, `code` and ~~old~~.";
        let blocks = parse(text);
        let find = |words: &str| {
            let mut pieces = blocks[0].pieces.iter();
            pieces.find(|piece| piece.text == words).unwrap().clone()
        };
        assert!(find("bold").bold && find("italic").italic);
        assert!(find("code").code && find("old").struck);
        assert_eq!(plain(text), "Use bold, italic, code and old.");
    }

    #[test]
    fn a_message_without_marks_stays_the_same() {
        for text in [
            "Hi Anna,\nthanks for the file_name_v2.\n\nBest,\nAnton",
            "3 * 4 = 12, and 5 > 4 & so on",
            "",
        ] {
            assert_eq!(plain(text), text);
        }
    }

    #[test]
    fn lists_have_their_markers_and_are_nested() {
        let text = "- one\n- two\n  1. first\n  2. second\n\nEnd";
        assert_eq!(plain(text), "• one\n• two\n  1. first\n  2. second\n\nEnd");
    }

    #[test]
    fn a_second_paragraph_of_a_list_item_has_no_marker() {
        let blocks = parse("- one\n\n  more\n- two");
        let markers: Vec<_> = blocks.iter().map(|one| one.marker.is_some()).collect();
        assert_eq!(markers, [true, false, true]);
    }

    #[test]
    fn headings_quotes_and_rules_are_told_apart() {
        let text = "# Top\n\n> said\n\n---\n\n### Low";
        let all = [
            Kind::Heading(1),
            Kind::Paragraph,
            Kind::Rule,
            Kind::Heading(3),
        ];
        assert_eq!(kinds(text), all);
        assert!(parse(text)[1].quote.is_some());
    }

    #[test]
    fn tables_are_plain_as_columns() {
        let text = "| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |";
        assert_eq!(plain(text), "A\tB\n1\t2\n3\t4");
    }

    #[test]
    fn a_link_keeps_its_address_in_plain_text() {
        let text = "See [the docs](https://example.com/a) or <https://example.com>.";
        assert_eq!(
            plain(text),
            "See the docs (https://example.com/a) or https://example.com."
        );
    }
}
