//! What each element looks like: the page's stylesheets, HTML's old attributes and its own
//! `style`, over what browsers give it to begin with.

use crate::{
    css::{self, Compound, Condition, Declaration, Relation, Rule},
    dom::Node,
    value::{Color, Length, Scale, color, length},
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    None,
    Inline,
    InlineBlock,
    Block,
    Table,
    InlineTable,
    RowGroup,
    Row,
    Cell,
    /// Its children side by side.
    Flex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Vertical {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
    /// Raised by this much.
    By(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Case {
    #[default]
    AsIs,
    Upper,
    Lower,
    Capital,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// In degrees, as CSS counts: 0 up, 90 to the right.
    pub angle: f32,
    pub from: Color,
    pub to: Color,
}

/// How a text looks: all of what's needed to shape and draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// As written, the first wanted most.
    pub families: Rc<str>,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    pub color: Color,
    pub background: Color,
    pub underline: bool,
    pub strike: bool,
    pub spacing: f32,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub display: Display,
    pub font: Font,
    pub case: Case,
    /// Times the text size, or pixels.
    pub line_height: Result<f32, f32>,
    pub align: Align,
    /// Where tables and boxes narrower than what they're in go: HTML's `align` and `<center>` move
    /// them as well, CSS's `text-align` only text.
    pub places: Align,
    pub right_to_left: bool,
    /// Whether line breaks and spaces are kept, and whether lines wrap.
    pub keeps_spaces: bool,
    pub wraps: bool,
    /// Long words may break anywhere.
    pub breaks_words: bool,
    pub list: ListMark,
    pub hidden: bool,
    pub collapses: bool,
    pub spacing: f32,

    // Not inherited.
    pub vertical: Vertical,
    pub float: Float,
    /// Goes below what floats before it.
    pub clears: bool,
    /// A table's, which stands over it.
    pub caption: bool,
    /// A picture's height for each of its width, as its attributes say: known before it's here.
    pub aspect: Option<f32>,
    /// How many columns and rows a cell takes.
    pub spans: (usize, usize),
    /// Top, right, bottom, left. Nothing is `auto`.
    pub margin: [Option<Length>; 4],
    pub padding: [Length; 4],
    pub border: [Border; 4],
    pub radius: [f32; 4],
    pub background: Color,
    pub gradient: Option<Gradient>,
    pub picture: Option<String>,
    pub width: Option<Length>,
    pub height: Option<Length>,
    pub min_width: Option<Length>,
    pub max_width: Option<Length>,
    pub min_height: Option<Length>,
    pub max_height: Option<Length>,
    /// Width and height include padding and border.
    pub border_box: bool,
    pub opacity: f32,
    /// What doesn't fit isn't shown.
    pub clips: bool,
    /// The gap between a flex box's children.
    pub gap: f32,
    pub column: bool,
    /// How many columns its blocks go in, as a newspaper's do.
    pub columns: usize,
    pub grows: bool,
    /// Between a flex box's children: 0 at the start, 0.5 in the middle, 1 at the end.
    pub justify: Align,
    pub spread: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListMark {
    #[default]
    Disc,
    Circle,
    Square,
    Decimal,
    Lower,
    Upper,
    Roman,
    None,
}

const NO_BORDER: Border = Border { width: 0., color: Color::CLEAR };

impl Style {
    /// The page's own.
    pub fn page(font: Font, line_height: f32) -> Self {
        Self {
            display: Display::Block,
            font,
            case: Case::AsIs,
            line_height: Ok(line_height),
            align: Align::Start,
            places: Align::Start,
            right_to_left: false,
            keeps_spaces: false,
            wraps: true,
            breaks_words: true,
            list: ListMark::Disc,
            hidden: false,
            collapses: false,
            spacing: 2.,
            vertical: Vertical::Baseline,
            float: Float::None,
            clears: false,
            caption: false,
            aspect: None,
            spans: (1, 1),
            margin: [Some(Length::px(0.)); 4],
            padding: [Length::px(0.); 4],
            border: [NO_BORDER; 4],
            radius: [0.; 4],
            background: Color::CLEAR,
            gradient: None,
            picture: None,
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            border_box: false,
            opacity: 1.,
            clips: false,
            gap: 0.,
            column: false,
            columns: 1,
            grows: false,
            justify: Align::Start,
            spread: false,
        }
    }

    /// What a child begins with: what's inherited, and nothing else.
    pub fn inherited(&self) -> Self {
        let page = Self::page(self.font.clone(), 1.);
        Self {
            display: Display::Inline,
            case: self.case,
            line_height: self.line_height,
            align: self.align,
            places: self.places,
            right_to_left: self.right_to_left,
            keeps_spaces: self.keeps_spaces,
            wraps: self.wraps,
            breaks_words: self.breaks_words,
            list: self.list,
            hidden: self.hidden,
            collapses: self.collapses,
            spacing: self.spacing,
            // Seen through what's in it, as it isn't a box of its own.
            opacity: self.opacity,
            ..page
        }
    }

    pub fn line(&self) -> f32 {
        match self.line_height {
            Ok(times) => times * self.font.size,
            Err(pixels) => pixels,
        }
    }
}

/// An element and those it's in, to match selectors.
pub struct Path<'a> {
    pub node: &'a Node,
    /// The elements around it, and which of its parent's it is.
    pub parent: Option<&'a Path<'a>>,
    pub place: usize,
    pub siblings: &'a [Node],
}

impl Path<'_> {
    fn is(&self, part: &Compound) -> bool {
        let node = self.node;
        part.tag.as_ref().is_none_or(|tag| tag == node.tag())
            && part.id.as_ref().is_none_or(|id| node.attribute("id") == Some(id))
            && part.classes.iter().all(|class| {
                node.attribute("class").is_some_and(|classes| classes.split_ascii_whitespace().any(|known| known == class))
            })
            && part.attributes.iter().all(|(name, wanted)| {
                let Some(value) = node.attribute(name) else {
                    return false;
                };
                match wanted {
                    None => true,
                    Some(('^', start)) => value.starts_with(start.as_str()),
                    Some(('$', end)) => value.ends_with(end.as_str()),
                    Some(('*', part)) => value.contains(part.as_str()),
                    Some(('~', word)) => value.split_ascii_whitespace().any(|known| known == word),
                    Some(('|', start)) => value == start || value.starts_with(&format!("{start}-")),
                    Some((_, whole)) => value == whole,
                }
            })
            && (!part.first_child || self.before().is_none())
            && (!part.last_child || !self.siblings[self.place + 1..].iter().any(|node| !node.tag().is_empty()))
    }

    /// The element right before it.
    fn before(&self) -> Option<Self> {
        let place = self.siblings[..self.place].iter().rposition(|node| !node.tag().is_empty())?;
        Some(Path { node: &self.siblings[place], parent: self.parent, place, siblings: self.siblings })
    }

    /// `steps` is how much looking is left for the whole page.
    fn matches(&self, parts: &[(Relation, Compound)], steps: &Cell<u32>) -> Match {
        let Some(((_, part), rest)) = parts.split_first() else {
            return Match::Yes;
        };
        if steps.get() == 0 {
            return Match::Never;
        }
        steps.set(steps.get() - 1);
        if !self.is(part) {
            return Match::No;
        }
        let Some((relation, _)) = rest.first() else {
            return Match::Yes;
        };
        match relation {
            // Further out may still do, for whoever looks among what's around.
            Relation::Parent => self.parent.map_or(Match::Never, |parent| parent.matches(rest, steps)),
            Relation::Ancestor | Relation::Same => {
                let mut around = self.parent;
                while let Some(path) = around {
                    match path.matches(rest, steps) {
                        Match::No => around = path.parent,
                        // What isn't around this isn't around anything further out either.
                        known => return known,
                    }
                }
                Match::Never
            }
            Relation::Previous => self.before().map_or(Match::No, |before| before.matches(rest, steps)),
            Relation::Earlier => {
                let mut before = self.before();
                while let Some(path) = before {
                    match path.matches(rest, steps) {
                        Match::No => before = path.before(),
                        known => return known,
                    }
                }
                Match::No
            }
        }
    }
}

enum Match {
    Yes,
    No,
    /// Nor would anything further out.
    Never,
}

/// Looks at elements for a whole page's rules. Real mail needs a few hundred thousand at most.
const STEPS: u32 = 20_000_000;

/// The rules that hold on a page of some width.
pub struct Holding<'a> {
    rules: Vec<&'a Rule>,
    steps: Cell<u32>,
}

/// The page's stylesheets, and what decides which of their rules hold.
pub struct Sheets {
    rules: Vec<Rule>,
}

impl Sheets {
    pub fn read(styles: &[String]) -> Self {
        Self { rules: styles.iter().flat_map(|style| css::rules(style)).collect() }
    }

    /// Whether the page has something to say about dark windows.
    pub fn knows_dark(&self) -> bool {
        self.rules.iter().any(|rule| {
            rule.media.iter().flatten().any(|all| all.contains(&Condition::Dark(true)) && !all.contains(&Condition::Never))
        })
    }

    /// The rules that hold on a page this wide.
    pub fn holding(&self, width: f32, dark: bool) -> Holding<'_> {
        let holds = |condition: &Condition| match condition {
            Condition::MinWidth(least) => width >= *least,
            Condition::MaxWidth(most) => width <= *most,
            Condition::Dark(wanted) => *wanted == dark,
            Condition::Never => false,
        };
        let rules = self.rules.iter().filter(|rule| rule.media.as_ref().is_none_or(|any| any.iter().any(|all| all.iter().all(holds))));
        Holding { rules: rules.collect(), steps: Cell::new(STEPS) }
    }
}

/// Works out an element's style from the one around it.
pub fn style(path: &Path<'_>, around: &Style, rules: &Holding<'_>, scale: f32) -> Style {
    let mut style = around.inherited();
    first(path, around, &mut style, scale);
    // The page's own, the least particular first.
    let mut found: Vec<((usize, usize, usize), usize, &Declaration)> = Vec::new();
    for (order, rule) in rules.rules.iter().enumerate() {
        let weight = rule
            .selectors
            .iter()
            .filter(|selector| matches!(path.matches(&selector.parts, &rules.steps), Match::Yes))
            .map(|selector| selector.weight())
            .max();
        if let Some(weight) = weight {
            found.extend(rule.declarations.iter().map(|declaration| (weight, order, declaration)));
        }
    }
    found.sort_by_key(|(weight, order, _)| (*weight, *order));
    let own = path.node.attribute("style").map(css::declarations).unwrap_or_default();
    let (sheet, sheet_important): (Vec<&Declaration>, Vec<&Declaration>) =
        found.iter().map(|(.., declaration)| *declaration).partition(|declaration| !declaration.important);
    let (inline, inline_important): (Vec<&Declaration>, Vec<&Declaration>) =
        own.iter().partition(|declaration| !declaration.important);
    let all: Vec<&Declaration> = [sheet, inline, sheet_important, inline_important].concat();
    // The text's size first: others are measured by it.
    let sizes = |declaration: &&&Declaration| matches!(declaration.name.as_str(), "font" | "font-size");
    for declaration in all.iter().filter(sizes) {
        set_size(&mut style, declaration, around, scale);
    }
    for declaration in all {
        set(&mut style, &declaration.name, &declaration.value, around, scale);
    }
    // Floating makes a box of it.
    if style.float != Float::None && matches!(style.display, Display::Inline | Display::InlineBlock) {
        style.display = Display::Block;
    }
    style
}

/// What browsers give an element, and its old attributes.
fn first(path: &Path<'_>, around: &Style, style: &mut Style, page: f32) {
    let node = path.node;
    let tag = node.tag();
    let em = style.font.size;
    let sides = |top: f32, bottom: f32| [Some(Length::px(top)), Some(Length::px(0.)), Some(Length::px(bottom)), Some(Length::px(0.))];
    match tag {
        "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figcaption" | "form"
        | "fieldset" | "address" | "details" | "summary" | "body" | "html" | "dl" | "dt" | "hgroup" | "legend" => {
            style.display = Display::Block;
        }
        "center" => {
            style.display = Display::Block;
            (style.align, style.places) = (Align::Center, Align::Center);
        }
        "p" => {
            style.display = Display::Block;
            style.margin = sides(em, em);
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let (size, margin) = match tag {
                "h1" => (2., 0.67),
                "h2" => (1.5, 0.83),
                "h3" => (1.17, 1.),
                "h4" => (1., 1.33),
                "h5" => (0.83, 1.67),
                _ => (0.67, 2.33),
            };
            style.display = Display::Block;
            style.font.size = em * size;
            style.font.weight = 700;
            style.margin = sides(em * size * margin, em * size * margin);
        }
        "ul" | "ol" | "menu" | "dir" => {
            style.display = Display::Block;
            let within = path.parent.is_some_and(|parent| within_list(parent));
            style.margin = if within { sides(0., 0.) } else { sides(em, em) };
            style.padding[if style.right_to_left { 1 } else { 3 }] = Length::px(40.);
            style.list = if tag == "ol" { ListMark::Decimal } else if within { ListMark::Circle } else { ListMark::Disc };
        }
        "li" => style.display = Display::Block,
        "dd" => {
            style.display = Display::Block;
            style.margin[3] = Some(Length::px(40.));
        }
        "blockquote" | "figure" => {
            style.display = Display::Block;
            style.margin = [Some(Length::px(em)), Some(Length::px(40.)), Some(Length::px(em)), Some(Length::px(40.))];
        }
        "pre" | "xmp" | "listing" => {
            style.display = Display::Block;
            style.margin = sides(em, em);
            style.keeps_spaces = true;
            style.font.families = "monospace".into();
        }
        "hr" => {
            style.display = Display::Block;
            style.margin = sides(em * 0.5, em * 0.5);
            style.border[0] = Border { width: 1., color: Color::rgb(0xc4c4c4) };
        }
        "b" | "strong" => style.font.weight = 700,
        "i" | "em" | "cite" | "var" | "dfn" => style.font.italic = true,
        "u" | "ins" => style.font.underline = true,
        "s" | "strike" | "del" => style.font.strike = true,
        "small" => style.font.size = em * 0.83,
        "big" => style.font.size = em * 1.2,
        "sub" => {
            style.font.size = em * 0.75;
            style.vertical = Vertical::By(-em * 0.2);
        }
        "sup" => {
            style.font.size = em * 0.75;
            style.vertical = Vertical::By(em * 0.35);
        }
        "code" | "kbd" | "samp" | "tt" => style.font.families = "monospace".into(),
        "mark" => style.font.background = Color::rgb(0xffff00),
        "a" if node.attribute("href").is_some() => {
            style.font.color = Color::rgb(0x1155cc);
            style.font.underline = true;
        }
        "button" => {
            style.display = Display::InlineBlock;
            style.padding = [Length::px(2.), Length::px(8.), Length::px(2.), Length::px(8.)];
            style.align = Align::Center;
        }
        "img" => style.display = Display::InlineBlock,
        "table" => {
            style.display = Display::Table;
            // Of what's around it, a table takes the text's color and family only.
            (style.align, style.places) = (Align::Start, Align::Start);
            style.border_box = true;
        }
        "thead" | "tbody" | "tfoot" => style.display = Display::RowGroup,
        "tr" => style.display = Display::Row,
        "td" | "th" => {
            style.display = Display::Cell;
            style.padding = [Length::px(1.); 4];
            style.vertical = Vertical::Middle;
            if tag == "th" {
                style.font.weight = 700;
                style.align = Align::Center;
            }
        }
        "caption" => {
            style.display = Display::Block;
            style.caption = true;
            style.align = Align::Center;
        }
        "colgroup" | "col" => style.display = Display::None,
        "nobr" => style.wraps = false,
        _ => {}
    }
    attributes(path, around, style, Scale { em: style.font.size, page });
}

fn within_list(path: &Path<'_>) -> bool {
    matches!(path.node.tag(), "ul" | "ol") || path.parent.is_some_and(within_list)
}

fn aligned(text: &str) -> Option<Align> {
    Some(match text.trim().to_ascii_lowercase().as_str() {
        "left" | "start" | "-webkit-left" => Align::Left,
        "center" | "middle" | "-webkit-center" => Align::Center,
        "right" | "end" | "-webkit-right" => Align::Right,
        "justify" => Align::Start,
        _ => return None,
    })
}

fn vertical(text: &str, scale: Scale) -> Option<Vertical> {
    Some(match text.trim().to_ascii_lowercase().as_str() {
        "top" | "text-top" => Vertical::Top,
        "middle" | "center" => Vertical::Middle,
        "bottom" | "text-bottom" => Vertical::Bottom,
        "baseline" => Vertical::Baseline,
        "sub" => Vertical::By(-scale.em * 0.2),
        "super" => Vertical::By(scale.em * 0.35),
        text => Vertical::By(length(text, scale)?.of(scale.em)),
    })
}

/// HTML's old attributes, which mail is still laid out with.
fn attributes(path: &Path<'_>, around: &Style, style: &mut Style, scale: Scale) {
    let node = path.node;
    let tag = node.tag();
    let table = |name: &str| {
        let mut path = path.parent;
        while let Some(around) = path {
            if around.node.tag() == "table" {
                return around.node.attribute(name);
            }
            path = around.parent;
        }
        None
    };
    let size = |name: &str| {
        let text = node.attribute(name)?;
        length(text, scale).filter(|length| length.of(100.) > 0. || text.trim().starts_with('0'))
    };
    if let Some(direction) = node.attribute("dir") {
        style.right_to_left = direction.eq_ignore_ascii_case("rtl");
    }
    if let Some(color) = node.attribute("bgcolor").and_then(Color::attribute) {
        style.background = color;
    }
    if let Some(address) = node.attribute("background").filter(|address| !address.trim().is_empty()) {
        style.picture = Some(address.trim().into());
    }
    match tag {
        "font" => {
            if let Some(color) = node.attribute("color").and_then(Color::attribute) {
                style.font.color = color;
            }
            if let Some(face) = node.attribute("face") {
                style.font.families = face.into();
            }
            if let Some(size) = node.attribute("size") {
                let size = size.trim();
                let step: i32 = size.trim_start_matches('+').parse().unwrap_or(3);
                let step = if size.starts_with(['+', '-']) { 3 + step } else { step };
                style.font.size = [10., 13., 16., 18., 24., 32., 48.][(step.clamp(1, 7) - 1) as usize];
            }
        }
        "body" => {
            if let Some(color) = node.attribute("text").and_then(Color::attribute) {
                style.font.color = color;
            }
        }
        "table" => {
            (style.width, style.height) = (size("width"), size("height"));
            if let Some(spacing) = node.attribute("cellspacing").and_then(|text| length(text, scale)) {
                style.spacing = spacing.pixels.max(0.);
            } else {
                style.spacing = 2.;
            }
            if let Some(border) = node.attribute("border") {
                let width = length(border, scale).map_or(1., |length| length.pixels).clamp(0., 100.);
                style.border = [Border { width, color: Color::rgb(0x808080) }; 4];
            }
            match node.attribute("align").and_then(aligned) {
                Some(Align::Center) => (style.margin[1], style.margin[3]) = (None, None),
                Some(Align::Left) => style.float = Float::Left,
                Some(Align::Right) => style.float = Float::Right,
                _ => {}
            }
        }
        "td" | "th" => {
            (style.width, style.height) = (size("width"), size("height"));
            if let Some(padding) = table("cellpadding").and_then(|text| length(text, scale)) {
                style.padding = [Length::px(padding.pixels.max(0.)); 4];
            }
            if table("border").is_some_and(|border| length(border, scale).is_none_or(|length| length.pixels > 0.)) {
                style.border = [Border { width: 1., color: Color::rgb(0x808080) }; 4];
            }
            let span = |name: &str| node.attribute(name).and_then(|text| text.trim().parse().ok()).unwrap_or(1);
            style.spans = (span("colspan"), span("rowspan"));
            if node.attribute("nowrap").is_some() {
                style.wraps = false;
            }
        }
        "img" => {
            (style.width, style.height) = (size("width"), size("height"));
            if let (Some(width), Some(height)) = (style.width, style.height)
                && width.share == 0.
                && height.share == 0.
                && width.pixels > 2.
                && height.pixels > 2.
            {
                style.aspect = Some(height.pixels / width.pixels);
            }
            if let Some(border) = node.attribute("border").and_then(|text| length(text, scale)) {
                style.border = [Border { width: border.pixels.clamp(0., 100.), color: style.font.color }; 4];
            }
            match node.attribute("align").and_then(aligned) {
                Some(Align::Left) => style.float = Float::Left,
                Some(Align::Right) => style.float = Float::Right,
                _ => {}
            }
        }
        "hr" => {
            style.width = size("width");
            if let Some(color) = node.attribute("color").and_then(Color::attribute) {
                style.border[0].color = color;
            }
            if let Some(thick) = size("size") {
                style.border[0].width = thick.pixels.clamp(0., 100.);
            }
        }
        "ol" => {
            style.list = match node.attribute("type") {
                Some("a") => ListMark::Lower,
                Some("A") => ListMark::Upper,
                Some("i" | "I") => ListMark::Roman,
                _ => style.list,
            };
        }
        _ => {}
    }
    if matches!(tag, "div" | "p" | "td" | "th" | "tr" | "tbody" | "thead" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
        && let Some(align) = node.attribute("align").and_then(aligned)
    {
        (style.align, style.places) = (align, align);
    } else if tag == "td" && matches!(around.align, Align::Start) {
        style.align = Align::Start;
    }
    if matches!(tag, "td" | "th" | "tr" | "tbody" | "thead" | "img")
        && let Some(place) = node.attribute("valign").or_else(|| (tag == "img").then(|| node.attribute("align")).flatten())
        && let Some(place) = vertical(place, scale)
    {
        style.vertical = place;
    } else if matches!(tag, "td" | "th")
        && let Some(row) = path.parent
        && let Some(place) = row.node.attribute("valign").and_then(|text| vertical(text, scale))
    {
        style.vertical = place;
    }
}

fn set_size(style: &mut Style, declaration: &Declaration, around: &Style, page: f32) {
    let scale = Scale { em: around.font.size, page };
    let read = |text: &str| -> Option<f32> {
        let size = match text.to_ascii_lowercase().as_str() {
            "xx-small" => 9.,
            "x-small" => 10.,
            "small" => 13.,
            "medium" => 16.,
            "large" => 18.,
            "x-large" => 24.,
            "xx-large" => 32.,
            "smaller" => around.font.size * 0.83,
            "larger" => around.font.size * 1.2,
            "inherit" => around.font.size,
            text => length(text, scale)?.of(around.font.size),
        };
        // Zero hides what's only for the list's preview.
        Some(size.clamp(0., 400.))
    };
    if declaration.name == "font-size" {
        if let Some(size) = read(&declaration.value) {
            style.font.size = size;
        }
        return;
    }
    // `font: italic bold 14px/1.5 Arial, sans-serif`
    let words = css::split(&declaration.value, char::is_whitespace);
    for (at, word) in words.iter().enumerate() {
        let (size, line) = word.split_once('/').map_or((*word, None), |(size, line)| (size, Some(line)));
        // A weight is a number as well.
        if size.parse::<f32>().is_ok() {
            continue;
        }
        if let Some(size) = read(size) {
            style.font.size = size;
            if let Some(line) = line {
                set(style, "line-height", line, around, page);
            }
            let families = words[at + 1..].join(" ");
            if !families.trim().is_empty() {
                style.font.families = families.trim().into();
            }
            break;
        }
    }
}

/// The address in `url(...)`.
fn address(text: &str) -> Option<String> {
    let at = text.to_ascii_lowercase().find("url(")?;
    let rest = &text[at + 4..];
    let end = rest.rfind(')').filter(|_| !rest.starts_with(['"', '\''])).or_else(|| {
        let quote = rest.chars().next()?;
        // Without its quotes' end it isn't one.
        if !matches!(quote, '"' | '\'') {
            return None;
        }
        Some(rest[1..].find(quote)? + 2)
    })?;
    let inner = rest[..end].split(')').next().filter(|_| !rest.starts_with(['"', '\''])).unwrap_or(&rest[..end]);
    let address = inner.trim().trim_matches(['"', '\'']).trim();
    (!address.is_empty()).then(|| address.to_owned())
}

fn gradient(text: &str) -> Option<Gradient> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find("gradient(")?;
    let inner = &lower[at + 9..];
    let inner = &inner[..inner.rfind(')')?];
    let parts = css::split(inner, |letter| letter == ',');
    let stops: Vec<Color> = parts
        .iter()
        .filter_map(|part| css::split(part.trim(), char::is_whitespace).into_iter().find_map(color))
        .collect();
    let first = parts.first()?.trim();
    let angle = match first {
        "to top" => 0.,
        "to right" => 90.,
        "to left" => 270.,
        "to top right" | "to right top" => 45.,
        "to bottom right" | "to right bottom" => 135.,
        "to bottom left" | "to left bottom" => 225.,
        "to top left" | "to left top" => 315.,
        first => first.strip_suffix("deg").and_then(|angle| angle.trim().parse().ok()).unwrap_or(180.),
    };
    Some(Gradient { angle, from: *stops.first()?, to: *stops.last()? })
}

/// Up to four values, for the top, right, bottom and left.
fn four<T: Copy>(values: &[T]) -> Option<[T; 4]> {
    Some(match values {
        [all] => [*all; 4],
        [ends, sides] => [*ends, *sides, *ends, *sides],
        [top, sides, bottom] => [*top, *sides, *bottom, *sides],
        [top, right, bottom, left, ..] => [*top, *right, *bottom, *left],
        [] => return None,
    })
}

fn border_width(text: &str, scale: Scale) -> Option<f32> {
    Some(match text {
        "thin" => 1.,
        "medium" => 3.,
        "thick" => 5.,
        text => length(text, scale)?.pixels.clamp(0., 200.),
    })
}

/// A border such as `1px solid #ccc`.
fn border(text: &str, style: &Style, scale: Scale) -> Border {
    let mut border = Border { width: 3., color: style.font.color };
    let mut drawn = false;
    for word in css::split(text, char::is_whitespace) {
        let lower = word.to_ascii_lowercase();
        match lower.as_str() {
            "" | "initial" | "inherit" => {}
            "none" | "hidden" => return NO_BORDER,
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => drawn = true,
            _ => {
                if let Some(width) = border_width(&lower, scale) {
                    border.width = width;
                } else if let Some(color) = color(word) {
                    border.color = color;
                }
            }
        }
    }
    if drawn { border } else { NO_BORDER }
}

fn set(style: &mut Style, name: &str, value: &str, around: &Style, page: f32) {
    let scale = Scale { em: style.font.size, page };
    let lower = value.trim().to_ascii_lowercase();
    let word = lower.as_str();
    let inherits = word == "inherit";
    let read = |text: &str| length(text, scale);
    // Never less than nothing. `calc(1000px - 200%)` may be, or not: that's seen once it's known of
    // what.
    let least = |text: &str| {
        read(text).map(|length| match length {
            Length { share, pixels } if share == 0. || pixels == 0. => Length { share: share.max(0.), pixels: pixels.max(0.) },
            both => both,
        })
    };
    // What isn't understood changes nothing.
    let sized = |text: &str, before: Option<Length>| match text {
        "auto" | "none" | "initial" | "unset" | "inherit" => None,
        text => least(text).or(before),
    };
    match name {
        "display" => {
            style.display = match word {
                "none" => Display::None,
                "inline" | "contents" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "inline-flex" => Display::InlineBlock,
                "block" | "list-item" | "flow-root" | "grid" => Display::Block,
                "flex" => Display::Flex,
                "table" => Display::Table,
                "inline-table" => Display::InlineTable,
                "table-row" => Display::Row,
                "table-row-group" | "table-header-group" | "table-footer-group" => Display::RowGroup,
                "table-cell" => Display::Cell,
                _ => style.display,
            };
        }
        "visibility" => style.hidden = matches!(word, "hidden" | "collapse"),
        "opacity" => {
            if let Ok(opacity) = word.parse::<f32>() {
                style.opacity = around.opacity * opacity.clamp(0., 1.);
            }
        }
        "color" => {
            if inherits {
                style.font.color = around.font.color;
            } else if let Some(color) = color(word) {
                style.font.color = color;
            }
        }
        "background-color" => {
            if let Some(color) = color(word) {
                style.background = color;
            }
        }
        "background" => {
            (style.background, style.picture, style.gradient) = (Color::CLEAR, None, None);
            if let Some(gradient) = gradient(value) {
                style.gradient = Some(gradient);
            } else {
                style.picture = address(value);
            }
            let named = css::split(word, char::is_whitespace).into_iter().rev().find_map(color);
            style.background = named.unwrap_or(Color::CLEAR);
        }
        "background-image" => {
            style.gradient = gradient(value);
            style.picture = if style.gradient.is_some() { None } else { address(value) };
        }
        "font" => {
            for word in css::split(word, char::is_whitespace) {
                if matches!(word, "bold" | "bolder" | "italic" | "oblique") || word.parse::<u16>().is_ok() {
                    let name = if matches!(word, "italic" | "oblique") { "font-style" } else { "font-weight" };
                    set(style, name, word, around, page);
                }
            }
        }
        "font-family" if !inherits => style.font.families = value.trim().into(),
        "font-weight" => {
            style.font.weight = match word {
                "normal" => 400,
                "bold" => 700,
                "bolder" => (around.font.weight + 300).min(900),
                "lighter" => around.font.weight.saturating_sub(300).max(100),
                word => word.parse().map_or(style.font.weight, |weight: u16| weight.clamp(100, 900)),
            };
        }
        "font-style" => style.font.italic = matches!(word, "italic" | "oblique"),
        "text-decoration" | "text-decoration-line" => {
            style.font.underline = word.contains("underline") || (inherits && around.font.underline);
            style.font.strike = word.contains("line-through");
        }
        "text-transform" => {
            style.case = match word {
                "uppercase" => Case::Upper,
                "lowercase" => Case::Lower,
                "capitalize" => Case::Capital,
                _ => Case::AsIs,
            };
        }
        "letter-spacing" => style.font.spacing = read(word).map_or(0., |length| length.pixels.clamp(-10., 100.)),
        "line-height" => {
            if word == "normal" {
                style.line_height = Ok(1.2);
            } else if let Ok(times) = word.parse::<f32>() {
                style.line_height = Ok(times.clamp(0., 20.));
            } else if let Some(length) = read(word) {
                style.line_height = Err(length.of(scale.em).max(0.));
            }
        }
        "text-align" => {
            if inherits {
                style.align = around.align;
            } else if let Some(align) = aligned(word) {
                (style.align, style.places) = (align, Align::Start);
            }
        }
        "vertical-align" => {
            if let Some(place) = vertical(word, scale) {
                style.vertical = place;
            }
        }
        "direction" => style.right_to_left = word == "rtl",
        "white-space" => {
            (style.keeps_spaces, style.wraps) = match word {
                "nowrap" => (false, false),
                "pre" => (true, false),
                "pre-wrap" | "break-spaces" | "pre-line" => (true, true),
                _ => (false, true),
            };
        }
        "list-style" | "list-style-type" => {
            for word in css::split(word, char::is_whitespace) {
                style.list = match word {
                    "none" => ListMark::None,
                    "disc" => ListMark::Disc,
                    "circle" => ListMark::Circle,
                    "square" => ListMark::Square,
                    "decimal" => ListMark::Decimal,
                    "lower-alpha" | "lower-latin" => ListMark::Lower,
                    "upper-alpha" | "upper-latin" => ListMark::Upper,
                    "lower-roman" | "upper-roman" => ListMark::Roman,
                    _ => style.list,
                };
            }
        }
        "float" => {
            style.float = match word {
                "left" => Float::Left,
                "right" => Float::Right,
                _ => Float::None,
            };
        }
        "overflow" | "overflow-y" => style.clips = matches!(word, "hidden" | "clip"),
        "clear" => style.clears = word != "none",
        "width" => style.width = sized(word, style.width),
        "height" => style.height = sized(word, style.height),
        "min-width" => style.min_width = sized(word, style.min_width),
        "max-width" => style.max_width = sized(word, style.max_width),
        "min-height" => style.min_height = sized(word, style.min_height),
        "max-height" => style.max_height = sized(word, style.max_height),
        "box-sizing" => style.border_box = word == "border-box",
        "border-collapse" => style.collapses = word == "collapse",
        "border-spacing" => {
            if let Some(spacing) = css::split(word, char::is_whitespace).first().and_then(|text| read(text)) {
                style.spacing = spacing.pixels.max(0.);
            }
        }
        "border-radius" => {
            let words: Vec<f32> = css::split(word.split('/').next().unwrap_or_default().trim(), char::is_whitespace)
                .into_iter()
                // A share of a size that isn't known yet: as round as it goes.
                .filter_map(|text| read(text).map(|length| if length.share > 0. { 9999. } else { length.pixels.max(0.) }))
                .collect();
            if let Some([a, b, c, d]) = four(&words) {
                style.radius = [a, b, c, d];
            }
        }
        "border-top-left-radius" => style.radius[0] = read(word).map_or(0., |length| length.pixels.max(0.)),
        "border-top-right-radius" => style.radius[1] = read(word).map_or(0., |length| length.pixels.max(0.)),
        "border-bottom-right-radius" => style.radius[2] = read(word).map_or(0., |length| length.pixels.max(0.)),
        "border-bottom-left-radius" => style.radius[3] = read(word).map_or(0., |length| length.pixels.max(0.)),
        "border" => style.border = [border(value, style, scale); 4],
        "border-width" => {
            let widths: Vec<f32> = css::split(word, char::is_whitespace).into_iter().filter_map(|text| border_width(text, scale)).collect();
            if let Some(widths) = four(&widths) {
                for (border, width) in style.border.iter_mut().zip(widths) {
                    border.width = width;
                }
            }
        }
        "border-color" => {
            let colors: Vec<Color> = css::split(word, char::is_whitespace).into_iter().filter_map(color).collect();
            if let Some(colors) = four(&colors) {
                for (border, color) in style.border.iter_mut().zip(colors) {
                    border.color = color;
                }
            }
        }
        "border-style" if matches!(word, "none" | "hidden") => style.border = [NO_BORDER; 4],
        "border-style" => {
            for border in &mut style.border {
                if border.color.is_clear() {
                    border.color = style.font.color;
                    if border.width == 0. {
                        border.width = 3.;
                    }
                }
            }
        }
        "margin" => {
            let words: Vec<Option<Length>> = css::split(word, char::is_whitespace).into_iter().filter(|word| !word.is_empty()).map(read).collect();
            if let Some(margin) = four(&words) {
                style.margin = margin;
            }
        }
        "padding" => {
            let words: Vec<Length> = css::split(word, char::is_whitespace).into_iter().filter_map(least).collect();
            if let Some(padding) = four(&words) {
                style.padding = padding;
            }
        }
        "word-break" | "overflow-wrap" | "word-wrap" => {
            style.breaks_words = !matches!(word, "normal" | "keep-all") || style.breaks_words;
        }
        "gap" | "column-gap" => style.gap = read(word).map_or(0., |length| length.pixels.max(0.)),
        "columns" | "column-count" => {
            let count = css::split(word, char::is_whitespace).into_iter().find_map(|word| word.parse::<usize>().ok());
            style.columns = count.unwrap_or(1).clamp(1, 6);
        }
        "flex-direction" => style.column = word.starts_with("column"),
        "flex" | "flex-grow" => style.grows = word.split(' ').next().and_then(|grow| grow.parse::<f32>().ok()).is_some_and(|grow| grow > 0.) || word == "auto",
        "justify-content" => {
            style.spread = word.starts_with("space");
            style.justify = match word {
                "center" => Align::Center,
                "flex-end" | "end" | "right" => Align::Right,
                _ => Align::Left,
            };
        }
        "align-items" => {
            style.vertical = match word {
                "center" => Vertical::Middle,
                "flex-end" | "end" => Vertical::Bottom,
                _ => Vertical::Top,
            };
        }
        _ => {
            let side = |rest: &str| ["top", "right", "bottom", "left"].iter().position(|side| *side == rest);
            if let Some(at) = name.strip_prefix("margin-").and_then(side) {
                style.margin[at] = read(word);
            } else if let Some(at) = name.strip_prefix("padding-").and_then(side) {
                if let Some(padding) = least(word) {
                    style.padding[at] = padding;
                }
            } else if let Some(rest) = name.strip_prefix("border-") {
                if let Some(at) = side(rest) {
                    style.border[at] = border(value, style, scale);
                } else if let Some((at, what)) = rest.split_once('-').and_then(|(at, what)| Some((side(at)?, what))) {
                    match what {
                        "width" => style.border[at].width = border_width(word, scale).unwrap_or(0.),
                        "color" => style.border[at].color = color(word).unwrap_or(style.border[at].color),
                        "style" if matches!(word, "none" | "hidden") => style.border[at] = NO_BORDER,
                        _ => {}
                    }
                }
            }
        }
    }
}
