//! Lays out HTML email: what Gmail shows of it, and nothing that runs. It draws nothing itself:
//! it's told how wide text is, and gives back what goes where.

mod boxes;
mod css;
mod dom;
mod layout;
mod style;
mod value;

pub use style::{Border, Font, Gradient};
pub use value::Color;

use boxes::Builder;
use layout::Layout;
use style::{Sheets, Style};

/// What only who draws knows.
pub trait Measure {
    /// How wide a text without line breaks is.
    fn width(&self, text: &str, font: &Font) -> f32;
    /// How far a font goes up from its baseline, and down.
    fn heights(&self, font: &Font) -> (f32, f32);
    /// How big a picture is, if it's here.
    fn picture(&self, address: &str) -> Option<(f32, f32)>;
}

/// Something to draw, and where.
#[derive(Clone, Debug)]
pub struct Item {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub shape: Shape,
    /// Which of the page's links it's part of.
    pub link: Option<u32>,
    pub opacity: f32,
}

#[derive(Clone, Debug)]
pub enum Shape {
    Box {
        background: Color,
        gradient: Option<Gradient>,
        /// Fills it, behind what's in it.
        picture: Option<String>,
        /// Top, right, bottom, left.
        border: [Border; 4],
        /// Top left, top right, bottom right, bottom left.
        radius: [f32; 4],
    },
    Text {
        text: String,
        font: Font,
        /// From its top.
        baseline: f32,
    },
    Picture { address: String, alt: String, radius: [f32; 4] },
}

/// A message, laid out.
#[derive(Clone, Debug)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    pub links: Vec<String>,
    /// What's behind it all.
    pub background: Color,
}

impl Page {
    /// Makes it bigger or smaller, with all that's in it.
    pub fn scale(&mut self, by: f32) {
        self.width *= by;
        self.height *= by;
        for item in &mut self.items {
            for length in [&mut item.x, &mut item.y, &mut item.width, &mut item.height] {
                *length *= by;
            }
            match &mut item.shape {
                Shape::Box { border, radius, .. } => {
                    border.iter_mut().for_each(|border| border.width *= by);
                    radius.iter_mut().for_each(|radius| *radius *= by);
                }
                Shape::Text { font, baseline, .. } => {
                    font.size *= by;
                    font.spacing *= by;
                    *baseline *= by;
                }
                Shape::Picture { radius, .. } => radius.iter_mut().for_each(|radius| *radius *= by),
            }
        }
    }

    /// Whether it says nothing of its own about how it looks: only text, on white at most. Most of
    /// what people write to one another is.
    pub fn is_plain(&self) -> bool {
        let white = |color: Color| color.is_clear() || color.brightness() > 0.97;
        white(self.background)
            && self.items.iter().all(|item| match &item.shape {
                Shape::Box { background, gradient, picture, .. } => {
                    white(*background) && gradient.is_none() && picture.is_none()
                }
                Shape::Text { font, .. } => font.color.brightness() < 0.75 && white(font.background),
                Shape::Picture { .. } => false,
            })
    }
}

/// A message's HTML as it can stand in another: only what may be shown, whole, with its styles.
pub fn quotable(html: &str) -> String {
    let document = dom::parse(html);
    let mut quoted = String::with_capacity(html.len());
    for style in &document.styles {
        // Nothing in a style can end it.
        if !style.contains('<') {
            quoted.push_str("<style>");
            quoted.push_str(style);
            quoted.push_str("</style>");
        }
    }
    for child in document.body.children() {
        dom::write(child, &mut quoted);
    }
    quoted
}

/// A message, read once and laid out as often as its room changes.
pub struct Message {
    document: dom::Document,
    sheets: Sheets,
}

impl Message {
    pub fn read(html: &str) -> Self {
        let document = dom::parse(html);
        let sheets = Sheets::read(&document.styles);
        Self { document, sheets }
    }

    /// Whether it was made to be seen in a dark window as well.
    pub fn knows_dark(&self) -> bool {
        self.sheets.knows_dark()
    }

    /// Lays it out in a room this wide, with `font` for what doesn't say.
    pub fn lay_out(&self, width: f32, dark: bool, font: &Font, measure: &dyn Measure) -> Page {
        let page = Style::page(font.clone(), 1.5);
        let mut builder = Builder { rules: self.sheets.holding(width, dark), page: width, links: Vec::new() };
        let mut body = builder.page(&self.document.body, &page);
        // The body's color is the whole page's.
        let background = std::mem::replace(&mut body.style.background, Color::CLEAR);
        let mut layout = Layout { measure, items: Vec::new() };
        let (width, height) = layout.page(&body, width.max(1.));
        Page { width, height, items: layout.items, links: builder.links, background }
    }

    /// The addresses of the pictures it wants, but for the dots that only tell it was read.
    pub fn pictures(&self, width: f32, font: &Font, measure: &dyn Measure) -> Vec<String> {
        let mut wanted: Vec<String> = Vec::new();
        for item in self.lay_out(width, false, font, measure).items {
            let address = match item.shape {
                Shape::Picture { address, .. } => address,
                Shape::Box { picture: Some(address), .. } => address,
                _ => continue,
            };
            if !wanted.contains(&address) {
                wanted.push(address);
            }
        }
        wanted
    }
}

#[cfg(test)]
mod tests;
