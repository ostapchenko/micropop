//! Draws Markdown with the text system of `AppKit`.

use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, Message as _, define_class, msg_send};
use objc2_app_kit::{
    NSBackgroundColorAttributeName, NSBezierPath, NSColor, NSFont, NSFontAttributeName,
    NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSLayoutManager,
    NSLinkAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSStrikethroughStyleAttributeName, NSTextBlock, NSTextBlockLayer, NSTextBlockValueType,
    NSTextTable, NSTextTableBlock, NSView,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSDictionary, NSInteger,
    NSMutableAttributedString, NSNumber, NSPoint, NSRange, NSRect, NSRectEdge, NSSize, NSString,
    NSURL,
};

use super::color::shade;
use crate::markdown::{Block, Cell, Kind, Piece, parse};

/// The space between two blocks, and between the items of a list.
const GAP: f64 = 8.0;
const ITEM_GAP: f64 = 3.0;
/// How far each list is moved to the right, which is also the room for its markers.
const INDENT: f64 = 18.0;
const CODE_PADDING: f64 = 10.0;
const CODE_RADIUS: f64 = 8.0;
const CODE_SHADE: f64 = 0.09;
const INLINE_SHADE: f64 = 0.12;
const QUOTE_BAR: f64 = 3.0;
const QUOTE_PADDING: f64 = 10.0;
const QUOTE_SHADE: f64 = 0.7;
const CELL_PADDING: f64 = 5.0;

define_class!(
    // SAFETY: NSTextBlock puts no requirements on subclasses that only draw, and CodeBlock does
    // not implement Drop.
    #[unsafe(super(NSTextBlock))]
    /// The background of code, with round corners.
    struct CodeBlock;

    impl CodeBlock {
        #[unsafe(method(drawBackgroundWithFrame:inView:characterRange:layoutManager:))]
        fn draw_background(
            &self,
            frame: NSRect,
            _view: &NSView,
            _range: NSRange,
            _layout: &NSLayoutManager,
        ) {
            // The frame has the margins in it.
            let margin = |edge| self.widthForLayer_edge(NSTextBlockLayer::Margin, edge);
            let (left, top) = (margin(NSRectEdge::MinX), margin(NSRectEdge::MinY));
            let size = NSSize::new(
                frame.size.width - left,
                frame.size.height - top - margin(NSRectEdge::MaxY),
            );
            let origin = NSPoint::new(frame.origin.x + left, frame.origin.y + top);
            let frame = NSRect::new(origin, size);
            shade(CODE_SHADE).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                frame,
                CODE_RADIUS,
                CODE_RADIUS,
            )
            .fill();
        }
    }
);

impl CodeBlock {
    fn block() -> Retained<NSTextBlock> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSTextBlock's `init` takes no arguments and returns the initialised object.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        fill(&this);
        this.setWidth_type_forLayer(
            CODE_PADDING,
            NSTextBlockValueType::AbsoluteValueType,
            NSTextBlockLayer::Padding,
        );
        Retained::into_super(this)
    }
}

/// This Markdown, ready to be shown in letters of this size.
pub(in crate::ui) fn rich(text: &str, size: f64) -> Retained<NSAttributedString> {
    let blocks = parse(text);
    let mut writer = Writer {
        size,
        whole: NSMutableAttributedString::new(),
        quotes: HashMap::new(),
        tables: HashMap::new(),
    };
    for (place, block) in blocks.iter().enumerate() {
        let before = place.checked_sub(1).and_then(|place| blocks.get(place));
        writer.write(before, block, place + 1 == blocks.len());
    }
    Retained::into_super(writer.whole)
}

struct Writer {
    size: f64,
    whole: Retained<NSMutableAttributedString>,
    /// Blocks of one quote or table share these, which makes them one.
    quotes: HashMap<NSInteger, Retained<NSTextBlock>>,
    tables: HashMap<NSInteger, Retained<NSTextTable>>,
}

impl Writer {
    fn write(&mut self, before: Option<&Block>, block: &Block, last: bool) {
        let style = self.paragraph(before, block);
        if let Some(marker) = &block.marker {
            let marker = Piece {
                text: format!("{marker}\t"),
                ..Piece::default()
            };
            self.append(&marker, block, &style);
        }
        if block.kind == Kind::Rule {
            // Something has to be there for the line to belong to.
            let space = Piece {
                text: " ".into(),
                ..Piece::default()
            };
            self.append(&space, block, &style);
        }
        for piece in &block.pieces {
            self.append(piece, block, &style);
        }
        if !last || matches!(block.kind, Kind::Cell(_)) {
            let end = Piece {
                text: "\n".into(),
                ..Piece::default()
            };
            self.append(&end, block, &style);
        }
    }

    fn append(&self, piece: &Piece, block: &Block, style: &NSMutableParagraphStyle) {
        let color = if block.quote.is_some() {
            // The system's own color for this disappears on the pop-up's material.
            shade(QUOTE_SHADE)
        } else {
            NSColor::labelColor()
        };
        let font = self.font(piece, block.kind);
        // SAFETY: the constants are immutable strings that AppKit provides.
        let (font_key, color_key, style_key, back_key, strike_key, link_key) = unsafe {
            (
                NSFontAttributeName,
                NSForegroundColorAttributeName,
                NSParagraphStyleAttributeName,
                NSBackgroundColorAttributeName,
                NSStrikethroughStyleAttributeName,
                NSLinkAttributeName,
            )
        };
        let mut keys: Vec<&NSAttributedStringKey> = vec![font_key, color_key, style_key];
        let mut values: Vec<Retained<AnyObject>> =
            vec![font.into(), color.into(), style.retain().into()];
        if piece.code && block.kind != Kind::Code {
            keys.push(back_key);
            values.push(shade(INLINE_SHADE).into());
        }
        if piece.struck {
            keys.push(strike_key);
            values.push(NSNumber::new_isize(1).into());
        }
        if let Some(url) = piece.link.as_deref().and_then(web_address) {
            keys.push(link_key);
            values.push(url.into());
        }
        let attributes = NSDictionary::from_retained_objects(&keys, &values);
        // SAFETY: the attributes have the types their names ask for.
        let text = unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(&piece.text),
                Some(&attributes),
            )
        };
        self.whole.appendAttributedString(&text);
    }

    fn font(&self, piece: &Piece, kind: Kind) -> Retained<NSFont> {
        // SAFETY: the constants are numbers that AppKit provides.
        let (regular, semibold) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
        let heading = matches!(kind, Kind::Heading(_));
        let header = matches!(kind, Kind::Cell(Cell { row: 0, .. }));
        let bold = piece.bold || heading || header;
        let weight = if bold { semibold } else { regular };
        let size = match kind {
            Kind::Heading(1) => self.size + 5.0,
            Kind::Heading(2) => self.size + 3.0,
            Kind::Heading(3) => self.size + 1.0,
            Kind::Rule => 2.0,
            _ => self.size,
        };
        if piece.code || kind == Kind::Code {
            return NSFont::monospacedSystemFontOfSize_weight(size - 1.0, weight);
        }
        let font = NSFont::systemFontOfSize_weight(size, weight);
        if !piece.italic {
            return font;
        }
        let slanted = font.fontDescriptor().fontDescriptorWithSymbolicTraits(
            objc2_app_kit::NSFontDescriptorSymbolicTraits::TraitItalic,
        );
        NSFont::fontWithDescriptor_size(&slanted, size).unwrap_or(font)
    }

    fn paragraph(
        &mut self,
        before: Option<&Block>,
        block: &Block,
    ) -> Retained<NSMutableParagraphStyle> {
        let style = NSMutableParagraphStyle::new();
        let in_list = block.depth > 0 && before.is_some_and(|before| before.depth > 0);
        let cell = matches!(block.kind, Kind::Cell(_));
        // Space inside a table belongs to its cells.
        if before.is_some() && !cell {
            style.setParagraphSpacingBefore(if in_list { ITEM_GAP } else { GAP });
        }
        #[expect(clippy::cast_precision_loss, reason = "lists are a few levels deep")]
        let indent = block.depth as f64 * INDENT;
        style.setHeadIndent(indent);
        style.setFirstLineHeadIndent(if block.marker.is_some() {
            indent - INDENT
        } else {
            indent
        });
        style.setDefaultTabInterval(INDENT);
        style.setTabStops(Some(&NSArray::new()));
        let mut blocks: Vec<Retained<NSTextBlock>> = Vec::new();
        if let Some(quote) = block.quote {
            blocks.push(self.quotes.entry(quote).or_insert_with(quote_block).clone());
        }
        match block.kind {
            Kind::Code => {
                let code = CodeBlock::block();
                margins(&code, if before.is_some() { GAP } else { 0.0 }, indent);
                style.setParagraphSpacingBefore(0.0);
                style.setHeadIndent(0.0);
                style.setFirstLineHeadIndent(0.0);
                blocks.push(code);
            }
            Kind::Rule => blocks.push(rule_block()),
            Kind::Cell(cell) => blocks.push(self.cell(cell)),
            Kind::Paragraph | Kind::Heading(_) => {}
        }
        style.setTextBlocks(&NSArray::from_retained_slice(&blocks));
        style
    }

    fn cell(&mut self, cell: Cell) -> Retained<NSTextBlock> {
        let table = self.tables.entry(cell.table).or_insert_with(|| {
            let table = NSTextTable::new();
            table.setNumberOfColumns(cell.columns);
            table.setCollapsesBorders(true);
            fill(&table);
            // Or the border at the right would be cut off.
            margins(&table, GAP, 0.0);
            table.setWidth_type_forLayer_edge(
                1.0,
                NSTextBlockValueType::AbsoluteValueType,
                NSTextBlockLayer::Margin,
                NSRectEdge::MaxX,
            );
            table
        });
        let block = NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(
            NSTextTableBlock::alloc(),
            table,
            cell.row,
            1,
            cell.column,
            1,
        );
        let points = NSTextBlockValueType::AbsoluteValueType;
        block.setWidth_type_forLayer(CELL_PADDING, points, NSTextBlockLayer::Padding);
        block.setWidth_type_forLayer(1.0, points, NSTextBlockLayer::Border);
        block.setBorderColor(Some(&shade(0.2)));
        Retained::into_super(block)
    }
}

/// Makes a block as wide as the text. Without a width it has no edges either.
fn fill(block: &NSTextBlock) {
    block.setContentWidth_type(100.0, NSTextBlockValueType::PercentageValueType);
}

/// Above and below a block, and to its left.
fn margins(block: &NSTextBlock, vertical: f64, left: f64) {
    for (width, edge) in [
        (vertical, NSRectEdge::MinY),
        (GAP / 2.0, NSRectEdge::MaxY),
        (left, NSRectEdge::MinX),
    ] {
        block.setWidth_type_forLayer_edge(
            width,
            NSTextBlockValueType::AbsoluteValueType,
            NSTextBlockLayer::Margin,
            edge,
        );
    }
}

/// A bar on the left.
fn quote_block() -> Retained<NSTextBlock> {
    let block = NSTextBlock::new();
    fill(&block);
    let points = NSTextBlockValueType::AbsoluteValueType;
    let left = NSRectEdge::MinX;
    block.setWidth_type_forLayer_edge(QUOTE_BAR, points, NSTextBlockLayer::Border, left);
    block.setWidth_type_forLayer_edge(QUOTE_PADDING, points, NSTextBlockLayer::Padding, left);
    block.setBorderColor_forEdge(Some(&shade(0.3)), left);
    block
}

/// A line at the bottom.
fn rule_block() -> Retained<NSTextBlock> {
    let block = NSTextBlock::new();
    fill(&block);
    let points = NSTextBlockValueType::AbsoluteValueType;
    let bottom = NSRectEdge::MaxY;
    block.setWidth_type_forLayer_edge(1.0, points, NSTextBlockLayer::Border, bottom);
    block.setBorderColor_forEdge(Some(&shade(0.3)), bottom);
    block
}

/// An address that may be opened with a click. The text comes from an AI, so files and apps are
/// left out.
fn web_address(link: &str) -> Option<Retained<NSURL>> {
    let allowed = ["https://", "http://", "mailto:"];
    allowed
        .iter()
        .any(|start| link.to_ascii_lowercase().starts_with(start))
        .then(|| NSURL::URLWithString(&NSString::from_str(link)))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::plain;

    fn shown(text: &str) -> String {
        rich(text, 15.0).string().to_string()
    }

    #[test]
    fn code_can_be_selected_exactly_as_it_is() {
        assert_eq!(shown("```bash\ngit remote -v\n```"), "git remote -v");
        assert_eq!(shown("Hi,\n`x`"), "Hi,\nx");
    }

    #[test]
    fn only_web_and_mail_addresses_can_be_opened() {
        for link in ["https://example.com", "mailto:a@example.com", "HTTP://a.b"] {
            assert!(web_address(link).is_some(), "{link}");
        }
        for link in ["file:///etc/passwd", "x-apple.systempreferences:", "docs"] {
            assert!(web_address(link).is_none(), "{link}");
        }
    }

    #[test]
    fn a_long_answer_is_drawn_up_quickly_enough_to_be_typed_out() {
        let part =
            "## Title\n\nSome **bold** text with `code`.\n\n- one\n- two\n\n```\nlet a;\n```\n\n";
        let text = part.repeat(100);
        let started = std::time::Instant::now();
        rich(&text, 15.0);
        let time = started.elapsed();
        assert!(
            time.as_millis() < 400,
            "{time:?} for {}",
            plain(&text).len()
        );
    }
}
