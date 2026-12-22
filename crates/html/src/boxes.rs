//! The boxes a page is made of: its elements with their styles, sorted into what's laid out in
//! lines and what's laid out in blocks.

use crate::{
    dom::Node,
    style::{Case, Display, Float, Font, ListMark, Path, Style, Vertical, style},
    css::Rule,
};
use std::{cell::Cell, rc::Rc};

pub struct Boxed {
    pub style: Style,
    pub content: Content,
    pub link: Option<u32>,
    /// The narrowest and widest its content can be, once worked out.
    pub widths: Cell<Option<(f32, f32)>>,
}

pub enum Content {
    Blocks(Vec<Boxed>),
    Lines(Vec<Inline>),
    /// Its rows, by their groups.
    Table(Vec<Boxed>),
    Flex(Vec<Boxed>),
    Picture { address: String, alt: String },
}

pub enum Inline {
    Text { text: String, look: Rc<Look> },
    Break(Rc<Look>),
    Box(Box<Boxed>),
}

/// What a text in a line needs of its style.
#[derive(Debug)]
pub struct Look {
    pub font: Font,
    pub line: f32,
    pub vertical: Vertical,
    pub keeps_spaces: bool,
    pub wraps: bool,
    pub link: Option<u32>,
    pub hidden: bool,
    pub opacity: f32,
}

pub struct Builder<'a> {
    pub rules: Vec<&'a Rule>,
    pub page: f32,
    pub links: Vec<String>,
}

impl Boxed {
    fn new(style: Style, content: Content, link: Option<u32>) -> Self {
        Self { style, content, link, widths: Cell::new(None) }
    }

    /// A box that isn't in the page: around lines among blocks, or cells without a row.
    fn around(style: &Style, display: Display, content: Content, link: Option<u32>) -> Self {
        Self::new(Style { display, ..style.inherited() }, content, link)
    }
}

impl Look {
    fn of(style: &Style, link: Option<u32>) -> Rc<Self> {
        Rc::new(Self {
            font: style.font.clone(),
            line: style.line(),
            vertical: style.vertical,
            keeps_spaces: style.keeps_spaces,
            wraps: style.wraps,
            link,
            hidden: style.hidden,
            opacity: style.opacity,
        })
    }
}

/// What an element gives to the box it's in.
enum Piece {
    Inline(Inline),
    Block(Boxed),
}

impl Builder<'_> {
    pub fn page(&mut self, body: &Node, page: &Style) -> Boxed {
        let path = Path { node: body, parent: None, place: 0, siblings: std::slice::from_ref(body) };
        let mut own = style(&path, page, &self.rules, self.page);
        own.display = Display::Block;
        let content = self.content(&path, &own, None);
        Boxed::new(own, content, None)
    }

    /// The content of a box that isn't a line's.
    fn content(&mut self, path: &Path<'_>, own: &Style, link: Option<u32>) -> Content {
        let mut pieces = Vec::new();
        if path.node.tag() == "li"
            && let Some(mark) = mark(path, own)
        {
            // Beside the text, a gap from it, as wide as it is.
            pieces.push(Piece::Inline(Inline::Text { text: mark, look: Look::of(own, None) }));
        }
        self.children(path, own, link, &mut pieces);
        gather(pieces, own, link)
    }

    fn children(&mut self, path: &Path<'_>, around: &Style, link: Option<u32>, pieces: &mut Vec<Piece>) {
        let siblings = path.node.children();
        let look = Look::of(around, link);
        for (place, node) in siblings.iter().enumerate() {
            match node {
                Node::Text(text) => {
                    let text = match around.case {
                        Case::AsIs => text.clone(),
                        Case::Upper => text.to_uppercase(),
                        Case::Lower => text.to_lowercase(),
                        Case::Capital => capitals(text),
                    };
                    pieces.push(Piece::Inline(Inline::Text { text, look: look.clone() }));
                }
                Node::Element { .. } => {
                    self.element(&Path { node, parent: Some(path), place, siblings }, around, link, pieces);
                }
            }
        }
    }

    fn element(&mut self, path: &Path<'_>, around: &Style, link: Option<u32>, pieces: &mut Vec<Piece>) {
        let node = path.node;
        let mut own = style(path, around, &self.rules, self.page);
        if own.display == Display::None {
            return;
        }
        let link = match node.attribute("href").filter(|_| node.tag() == "a").map(str::trim) {
            Some(address) if !address.is_empty() => {
                let at = self.links.iter().position(|known| known == address).unwrap_or_else(|| {
                    self.links.push(address.to_owned());
                    self.links.len() - 1
                });
                Some(at as u32)
            }
            _ => link,
        };
        match node.tag() {
            "br" => return pieces.push(Piece::Inline(Inline::Break(Look::of(&own, link)))),
            "wbr" => return pieces.push(Piece::Inline(Inline::Text { text: "\u{200b}".into(), look: Look::of(&own, link) })),
            "img" => {
                let content = Content::Picture {
                    address: node.attribute("src").unwrap_or_default().trim().into(),
                    alt: node.attribute("alt").unwrap_or_default().trim().into(),
                };
                let block = matches!(own.display, Display::Block | Display::Table | Display::Flex);
                let boxed = Boxed::new(own, content, link);
                return pieces.push(if block { Piece::Block(boxed) } else { Piece::Inline(Inline::Box(Box::new(boxed))) });
            }
            _ => {}
        }
        // A colored text with room around it is a button, whatever it says it is.
        let roomy = own.padding.iter().any(|padding| padding.pixels > 0.) || own.border.iter().any(|border| border.width > 0. && !border.color.is_clear());
        if own.display == Display::Inline && roomy {
            own.display = Display::InlineBlock;
        }
        if own.display == Display::Inline {
            if !own.background.is_clear() {
                own.font.background = own.background;
            }
            return self.children(path, &own, link, pieces);
        }
        // Set on a box, it isn't its text's.
        own.font.background = crate::value::Color::CLEAR;
        let content = match own.display {
            Display::Table | Display::InlineTable => {
                let mut within = Vec::new();
                self.children(path, &own, link, &mut within);
                // A caption stays over it.
                let (over, rows): (Vec<Piece>, Vec<Piece>) = within
                    .into_iter()
                    .partition(|piece| matches!(piece, Piece::Block(boxed) if boxed.style.caption));
                if !over.is_empty() {
                    pieces.extend(over);
                }
                Content::Table(rows_of(rows, &own, link))
            }
            Display::Flex if !own.column => {
                let mut within = Vec::new();
                self.children(path, &own, link, &mut within);
                let content = gather(within, &own, link);
                match content {
                    Content::Blocks(boxes) => Content::Flex(boxes),
                    lines => Content::Flex(vec![Boxed::around(&own, Display::Block, lines, link)]),
                }
            }
            _ => self.content(path, &own, link),
        };
        let line = matches!(own.display, Display::InlineBlock | Display::InlineTable) && own.float == Float::None;
        let boxed = Boxed::new(own, content, link);
        pieces.push(if line { Piece::Inline(Inline::Box(Box::new(boxed))) } else { Piece::Block(boxed) });
    }
}

/// Sorts pieces: all in lines, or blocks with a box around the lines between them.
fn gather(pieces: Vec<Piece>, own: &Style, link: Option<u32>) -> Content {
    if pieces.iter().all(|piece| matches!(piece, Piece::Inline(_))) {
        let lines = pieces.into_iter().filter_map(|piece| match piece {
            Piece::Inline(inline) => Some(inline),
            Piece::Block(_) => None,
        });
        return Content::Lines(lines.collect());
    }
    let mut blocks = Vec::new();
    let mut lines: Vec<Inline> = Vec::new();
    // Spaces between blocks are only how the page was written.
    let shows = |lines: &[Inline]| {
        lines.iter().any(|inline| match inline {
            Inline::Text { text, look } => look.keeps_spaces || !text.trim_matches(is_space).is_empty(),
            _ => true,
        })
    };
    let mut close = |lines: &mut Vec<Inline>, blocks: &mut Vec<Boxed>| {
        let lines = std::mem::take(lines);
        if shows(&lines) {
            blocks.push(Boxed::around(own, Display::Block, Content::Lines(lines), link));
        }
    };
    for piece in pieces {
        match piece {
            Piece::Inline(inline) => lines.push(inline),
            Piece::Block(boxed) => {
                close(&mut lines, &mut blocks);
                blocks.push(boxed);
            }
        }
    }
    close(&mut lines, &mut blocks);
    Content::Blocks(blocks)
}

/// The spaces that collapse. One that doesn't break isn't among them.
pub fn is_space(letter: char) -> bool {
    matches!(letter, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// A table's rows, each a box with its cells. What isn't in one gets one.
fn rows_of(pieces: Vec<Piece>, own: &Style, link: Option<u32>) -> Vec<Boxed> {
    let mut rows: Vec<Boxed> = Vec::new();
    // What isn't in a row, until the next one.
    let mut loose: Vec<Piece> = Vec::new();
    let close = |loose: &mut Vec<Piece>, rows: &mut Vec<Boxed>| {
        let cells = cells_of(std::mem::take(loose), own, link);
        if !cells.is_empty() {
            rows.push(Boxed::around(own, Display::Row, Content::Blocks(cells), link));
        }
    };
    for piece in pieces {
        match piece {
            Piece::Block(boxed) if boxed.style.display == Display::RowGroup => {
                close(&mut loose, &mut rows);
                let group = boxed.style;
                let within = match boxed.content {
                    Content::Blocks(boxes) => boxes.into_iter().map(Piece::Block).collect(),
                    Content::Lines(lines) => lines.into_iter().map(Piece::Inline).collect(),
                    _ => vec![],
                };
                for mut row in rows_of(within, &group, link) {
                    if row.style.background.is_clear() {
                        row.style.background = group.background;
                    }
                    rows.push(row);
                }
            }
            Piece::Block(boxed) if boxed.style.display == Display::Row => {
                close(&mut loose, &mut rows);
                rows.push(row_of(boxed, link));
            }
            piece => loose.push(piece),
        }
    }
    close(&mut loose, &mut rows);
    rows
}

fn row_of(row: Boxed, link: Option<u32>) -> Boxed {
    let pieces: Vec<Piece> = match row.content {
        Content::Blocks(boxes) => boxes.into_iter().map(Piece::Block).collect(),
        Content::Lines(lines) => lines.into_iter().map(Piece::Inline).collect(),
        _ => vec![],
    };
    let cells = cells_of(pieces, &row.style, link);
    Boxed { content: Content::Blocks(cells), ..row }
}

/// Cells as they are, and one around everything else between two of them: that's how columns made
/// `display: block` for narrow windows come under one another.
fn cells_of(pieces: Vec<Piece>, own: &Style, link: Option<u32>) -> Vec<Boxed> {
    let mut cells: Vec<Boxed> = Vec::new();
    let mut loose: Vec<Piece> = Vec::new();
    let close = |loose: &mut Vec<Piece>, cells: &mut Vec<Boxed>| {
        let content = gather(std::mem::take(loose), own, link);
        let empty = match &content {
            Content::Blocks(boxes) => boxes.is_empty(),
            Content::Lines(lines) => {
                lines.iter().all(|line| matches!(line, Inline::Text { text, .. } if text.trim_matches(is_space).is_empty()))
            }
            _ => false,
        };
        if !empty {
            cells.push(Boxed::around(own, Display::Cell, content, link));
        }
    };
    for piece in pieces {
        match piece {
            Piece::Block(boxed) if boxed.style.display == Display::Cell => {
                close(&mut loose, &mut cells);
                cells.push(boxed);
            }
            piece => loose.push(piece),
        }
    }
    close(&mut loose, &mut cells);
    cells
}

fn capitals(text: &str) -> String {
    let mut start = true;
    let mut shown = String::with_capacity(text.len());
    for letter in text.chars() {
        if start && letter.is_alphanumeric() {
            shown.extend(letter.to_uppercase());
        } else {
            shown.push(letter);
        }
        start = !(letter.is_alphanumeric() || matches!(letter, '\'' | '’'));
    }
    shown
}

/// What stands before a list's item. It's hung in the room beside the text by the layout, which
/// knows it by the character it begins with.
pub const MARK: char = '\u{e000}';

fn mark(path: &Path<'_>, own: &Style) -> Option<String> {
    let number = || {
        let list = path.parent?.node;
        let start: i64 = list.attribute("start").and_then(|start| start.trim().parse().ok()).unwrap_or(1);
        let before = path.siblings[..path.place].iter().filter(|node| node.tag() == "li").count() as i64;
        Some(path.node.attribute("value").and_then(|value| value.trim().parse().ok()).unwrap_or(start.saturating_add(before)))
    };
    let mark = match own.list {
        ListMark::None => return None,
        ListMark::Disc => "•".into(),
        ListMark::Circle => "◦".into(),
        ListMark::Square => "▪".into(),
        ListMark::Decimal => format!("{}.", number()?),
        ListMark::Lower => format!("{}.", letters(number()?).to_lowercase()),
        ListMark::Upper => format!("{}.", letters(number()?)),
        ListMark::Roman => format!("{}.", roman(number()?)),
    };
    Some(format!("{MARK}{mark}"))
}

fn letters(number: i64) -> String {
    if !(1..100_000).contains(&number) {
        return number.to_string();
    }
    let (mut left, mut text) = (number, String::new());
    while left > 0 {
        left -= 1;
        text.insert(0, char::from(b'A' + (left % 26) as u8));
        left /= 26;
    }
    text
}

fn roman(number: i64) -> String {
    if !(1..4000).contains(&number) {
        return number.to_string();
    }
    let mut left = number;
    let mut text = String::new();
    for (value, letters) in [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"),
        (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ] {
        while left >= value {
            text.push_str(letters);
            left -= value;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_count() {
        assert_eq!((letters(1), letters(27), letters(0)), ("A".into(), "AA".into(), "0".into()));
        assert_eq!((roman(1994), roman(4)), ("mcmxciv".into(), "iv".into()));
        assert_eq!(capitals("don't stop-me ünd"), "Don't Stop-Me Ünd");
    }
}
