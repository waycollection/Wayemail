//! Where everything goes.

use crate::{
    Item, Measure, Shape,
    boxes::{Boxed, Content, Inline, Look, MARK, is_space},
    style::{Align, Border, Display, Float, Font, Style, Vertical},
    value::Length,
};
use std::{ops::Range, rc::Rc};
use unicode_bidi::{BidiInfo, Level};
use unicode_linebreak::{BreakOpportunity, linebreaks};

/// Wider than any page: for measuring how wide something would be with all the room.
const ENDLESS: f32 = 1e6;

pub struct Layout<'a> {
    pub measure: &'a dyn Measure,
    pub items: Vec<Item>,
}

/// How a box came out: its height, and its last line's place, if it has one.
#[derive(Clone, Copy, Default)]
struct Laid {
    height: f32,
    baseline: Option<f32>,
}

impl Style {
    fn padded(&self, whole: f32) -> [f32; 4] {
        let mut sides = self.padding.map(|padding| padding.of(whole).max(0.));
        for (side, border) in sides.iter_mut().zip(self.border) {
            *side += border.width;
        }
        sides
    }

    fn margins(&self, whole: f32) -> [f32; 4] {
        self.margin.map(|margin| margin.map_or(0., |margin| margin.of(whole)))
    }

    /// A given width or height as the whole box's, given what's between its edge and content.
    fn outer(&self, length: Option<Length>, whole: f32, around: f32) -> Option<f32> {
        length.map(|length| {
            let size = length.of(whole).max(0.);
            if self.border_box { size.max(around) } else { size + around }
        })
    }

    /// A width between the least and the most it may have.
    fn bounded(&self, width: f32, whole: f32, around: f32) -> f32 {
        let most = self.outer(self.max_width, whole, around).unwrap_or(f32::INFINITY);
        width.min(most).max(self.outer(self.min_width, whole, around).unwrap_or(0.))
    }
}

impl Layout<'_> {
    // --- How wide things are ---

    /// The narrowest and the widest a box can be, with its padding and border but not its margins.
    fn widths(&self, boxed: &Boxed) -> (f32, f32) {
        if let Some(widths) = boxed.widths.get() {
            return widths;
        }
        let style = &boxed.style;
        let sides = style.padded(0.);
        let around = sides[1] + sides[3];
        let with_margins = |child: &Boxed| {
            let margins = child.style.margins(0.);
            let (least, most) = self.widths(child);
            (least + margins[1] + margins[3], most + margins[1] + margins[3])
        };
        let (mut least, mut most) = match &boxed.content {
            Content::Blocks(children) => {
                let (mut least, mut most, mut row) = (0_f32, 0_f32, 0_f32);
                for child in children {
                    let (one, other) = with_margins(child);
                    least = least.max(one);
                    // What floats could all be side by side.
                    row = if child.style.float == Float::None { other } else { row + other };
                    most = most.max(row);
                }
                let columns = style.columns as f32;
                let gaps = style.gap * (columns - 1.);
                (least * columns + gaps, most * columns + gaps)
            }
            Content::Lines(lines) => self.lines_widths(lines),
            Content::Flex(children) => children.iter().map(with_margins).fold((0., 0.), |(least, most), (one, other)| {
                (least + one, most + other + style.gap)
            }),
            Content::Table(rows) => {
                let table = Table::new(rows, style);
                let columns = self.columns(&table);
                let gaps = table.gaps();
                let least: f32 = columns.iter().map(|column| column.least).sum();
                let mut most: f32 = columns.iter().map(|column| column.most.max(column.fixed.unwrap_or(0.))).sum();
                // Shares ask for the whole to be so wide that each is what it says.
                let shares: f32 = columns.iter().filter_map(|column| column.share).sum();
                for column in &columns {
                    if let Some(share) = column.share.filter(|share| *share > 0.01) {
                        most = most.max((column.most / share).min(4000.));
                    }
                }
                if (0.01..0.99).contains(&shares) {
                    let rest: f32 = columns.iter().filter(|column| column.share.is_none()).map(|column| column.most).sum();
                    most = most.max((rest / (1. - shares)).min(4000.));
                }
                (least + gaps, most.max(least) + gaps)
            }
            Content::Picture { .. } => {
                let (width, _) = self.picture(boxed, ENDLESS, true);
                // One that shrinks with what it's in can be as narrow as that is.
                let shrinks = [style.width, style.max_width].into_iter().flatten().any(|length| length.share > 0.);
                (if shrinks { 0. } else { width }, width)
            }
        };
        least += around;
        most += around;
        // A share of something that isn't known yet says nothing.
        let known = |length: Option<Length>| length.filter(|length| length.share == 0.);
        if !matches!(boxed.content, Content::Picture { .. }) {
            if let Some(width) = style.outer(known(style.width), 0., around) {
                let table = matches!(boxed.content, Content::Table(_));
                (least, most) = if table { (least.max(width), least.max(width)) } else { (width, width) };
            }
            if let Some(width) = style.outer(known(style.max_width), 0., around) {
                (least, most) = (least.min(width), most.min(width));
            }
            if let Some(width) = style.outer(known(style.min_width), 0., around) {
                (least, most) = (least.max(width), most.max(width));
            }
        }
        boxed.widths.set(Some((least, most)));
        (least, most)
    }

    fn lines_widths(&self, lines: &[Inline]) -> (f32, f32) {
        let text = Text::new(lines);
        let (mut least, mut most, mut line) = (0_f32, 0_f32, 0_f32);
        // Spaces at a line's end don't count.
        let mut spaces = 0.;
        for word in self.words(&text, None) {
            // Long words can break, but a table doesn't get narrow for it unless told to.
            if word.wraps {
                least = least.max(word.least);
            }
            line += word.width;
            spaces = if word.spaces == word.width { spaces + word.spaces } else { word.spaces };
            if word.ends {
                (most, line, spaces) = (most.max(line - spaces), 0., 0.);
            }
        }
        most = most.max(line - spaces);
        let kept = lines.iter().all(|inline| matches!(inline, Inline::Text { look, .. } | Inline::Break(look) if !look.wraps));
        if kept && !lines.is_empty() {
            least = most;
        }
        (least, most.max(least))
    }

    /// How big a picture is, within a width.
    fn picture(&self, boxed: &Boxed, whole: f32, endless: bool) -> (f32, f32) {
        let Content::Picture { address, .. } = &boxed.content else {
            return (0., 0.);
        };
        let style = &boxed.style;
        let natural = self.measure.picture(address).filter(|(width, height)| *width > 0. && *height > 0.);
        let known = |length: Option<Length>| length.filter(|length| !endless || length.share == 0.);
        let mut width = known(style.width).map(|length| length.of(whole).max(0.));
        let mut height = style.height.filter(|length| length.share == 0.).map(|length| length.pixels.max(0.));
        let ratio = natural.map(|(width, height)| height / width).or(style.aspect);
        (width, height) = match (width, height, ratio, natural) {
            (None, None, _, Some((width, height))) => (Some(width), Some(height)),
            (Some(width), None, Some(ratio), _) => (Some(width), Some(width * ratio)),
            (None, Some(height), Some(ratio), _) => (Some(height / ratio), Some(height)),
            sizes => (sizes.0, sizes.1),
        };
        let (mut width, mut height) = (width.unwrap_or(0.), height.unwrap_or(0.));
        if let Some(most) = known(style.max_width).map(|length| length.of(whole))
            && width > most
        {
            // The height goes with it, unless it was given.
            if style.height.is_none() || ratio.is_none() {
                height *= most / width.max(1.);
            }
            width = most;
        }
        if let Some(most) = style.max_height.filter(|length| length.share == 0.).map(|length| length.pixels)
            && height > most
        {
            if style.width.is_none() {
                width *= most / height.max(1.);
            }
            height = most;
        }
        (width.max(0.), height.max(0.))
    }

    // --- Boxes ---

    /// The page: its body, as wide as the window or as its content needs.
    pub fn page(&mut self, body: &Boxed, width: f32) -> (f32, f32) {
        let margins = body.style.margins(width);
        let laid = self.block(body, margins[3], margins[0], (width - margins[1] - margins[3]).max(1.), false);
        // What can't get narrower goes over the edge, and the page is as wide as that.
        let edge = self.items.iter().map(|item| item.x + item.width).fold(width, f32::max);
        (edge.min(ENDLESS), margins[0] + laid.height + margins[2])
    }

    fn emit(&mut self, x: f32, y: f32, width: f32, height: f32, shape: Shape, link: Option<u32>, opacity: f32) {
        self.items.push(Item { x, y, width, height, shape, link, opacity });
    }

    /// The box's own look, under what's in it. It's as tall as that comes out: see `finish`.
    fn begin(&mut self, style: &Style, x: f32, y: f32, width: f32) -> Option<usize> {
        let seen = !style.hidden
            && (!style.background.is_clear()
                || style.gradient.is_some()
                || style.picture.is_some()
                || style.border.iter().any(|border| border.width > 0. && !border.color.is_clear()));
        if !seen {
            return None;
        }
        let shape = Shape::Box {
            background: style.background,
            gradient: style.gradient.clone(),
            picture: style.picture.clone(),
            border: style.border,
            radius: style.radius,
        };
        self.emit(x, y, width, 0., shape, None, style.opacity);
        Some(self.items.len() - 1)
    }

    fn finish(&mut self, begun: Option<usize>, height: f32) {
        if let Some(at) = begun {
            self.items[at].height = height;
        }
    }

    /// How wide a block is in a room, and where: its left edge.
    fn place(&self, boxed: &Boxed, room: f32, places: Align) -> (f32, f32) {
        let style = &boxed.style;
        let margins = style.margins(room);
        let sides = style.padded(room);
        let around = sides[1] + sides[3];
        let free = (room - margins[1] - margins[3]).max(0.);
        let shrinks = matches!(style.display, Display::Table | Display::InlineTable | Display::InlineBlock)
            || style.float != Float::None;
        let width = match &boxed.content {
            Content::Picture { .. } => self.picture(boxed, room, false).0 + around,
            _ => {
                let (least, most) = if shrinks { self.widths(boxed) } else { (0., 0.) };
                let given = style.outer(style.width, room, around);
                let width = given.unwrap_or(if shrinks { most.min(free).max(least) } else { free });
                let width = style.bounded(width, room, around);
                if matches!(boxed.content, Content::Table(_)) { width.max(least) } else { width }
            }
        };
        let left = (room - margins[1] - margins[3] - width).max(0.);
        let x = match (style.margin[3], style.margin[1]) {
            (None, None) => left / 2.,
            (None, Some(_)) => left,
            (Some(_), None) => 0.,
            _ if style.float != Float::None => 0.,
            _ => match places {
                Align::Center => left / 2.,
                Align::Right => left,
                Align::Start if style.right_to_left => left,
                _ => 0.,
            },
        };
        (x + margins[3], width)
    }

    /// The margin that stands over a block (side 0) or under it (side 2): its own, joined with its
    /// first or last child's where nothing keeps that in.
    fn outer_margin(boxed: &Boxed, side: usize, room: f32) -> f32 {
        let mut margin = 0.;
        let mut boxed = boxed;
        loop {
            margin = join(margin, boxed.style.margins(room)[side]);
            let Content::Blocks(children) = &boxed.content else {
                return margin;
            };
            let next = if side == 0 { children.first() } else { children.last() };
            match next.filter(|_| Self::lets_through(boxed, side)) {
                Some(next) => boxed = next,
                None => return margin,
            }
        }
    }

    /// Whether a child's margin at this side goes out through the block.
    fn lets_through(boxed: &Boxed, side: usize) -> bool {
        let style = &boxed.style;
        style.display == Display::Block
            && style.float == Float::None
            && style.border[side].width == 0.
            && style.padding[side] == Length::default()
            && (side == 0 || style.height.is_none())
    }

    /// Lays out a block whose outer width is known, at a place. `through`: its children's margins
    /// at its ends were counted outside already.
    fn block(&mut self, boxed: &Boxed, x: f32, y: f32, width: f32, through: bool) -> Laid {
        let style = &boxed.style;
        if let Content::Picture { address, alt } = &boxed.content {
            return self.draw_picture(boxed, address, alt, x, y, width);
        }
        let sides = style.padded(width);
        // Hidden by having no size: what's in it isn't even laid out.
        let none = |length: Option<Length>| length.is_some_and(|length| length.share == 0. && length.pixels < 1.);
        if style.clips && (none(style.height) || none(style.max_height) || none(style.width) || none(style.max_width)) {
            return Laid::default();
        }
        let first = self.items.len();
        let begun = self.begin(style, x, y, width);
        let (left, top, inner) = (x + sides[3], y + sides[0], (width - sides[1] - sides[3]).max(0.));
        let given = style.outer(style.height.filter(|height| height.share == 0.), 0., sides[0] + sides[2]);
        let laid = match &boxed.content {
            Content::Blocks(children) if style.columns > 1 => self.in_columns(children, style, left, top, inner),
            Content::Blocks(children) => self.blocks(children, style, left, top, inner, through && Self::lets_through(boxed, 0), through && Self::lets_through(boxed, 2)),
            Content::Lines(lines) => self.lines(lines, style, left, top, inner),
            Content::Flex(children) => self.flex(children, style, left, top, inner),
            Content::Table(rows) => {
                let room = given.map(|height| height - sides[0] - sides[2]);
                self.table(rows, style, left, top, inner, room)
            }
            Content::Picture { .. } => Laid::default(),
        };
        let mut height = laid.height + sides[0] + sides[2];
        let table = matches!(boxed.content, Content::Table(_));
        if let Some(given) = given {
            // What doesn't fit is shown all the same, and nothing goes under it.
            height = if table { height.max(given) } else { given.max(height) };
        }
        if style.clips {
            let fixed = style.height.or(style.max_height).filter(|length| length.share == 0.);
            if let Some(most) = style.outer(fixed, 0., sides[0] + sides[2]).filter(|most| *most < height) {
                height = most;
                // Whole things only: none is cut in the middle.
                let mut at = 0;
                self.items.retain(|item| {
                    at += 1;
                    at <= first + 1 || item.y < y + most - 1.
                });
            }
        }
        let least = style.outer(style.min_height.filter(|length| length.share == 0.), 0., sides[0] + sides[2]);
        height = height.max(least.unwrap_or(0.));
        self.finish(begun, height);
        Laid { height, baseline: laid.baseline.map(|baseline| baseline + sides[0]) }
    }

    fn draw_picture(&mut self, boxed: &Boxed, address: &str, alt: &str, x: f32, y: f32, width: f32) -> Laid {
        let style = &boxed.style;
        let sides = style.padded(width);
        let inner = (width - sides[1] - sides[3]).max(0.);
        let (own, own_height) = self.picture(boxed, inner.max(1.), false);
        // As wide as it was made to be, and as tall as goes with that.
        let height = if own > inner + 0.5 && style.height.is_none() { own_height * inner / own } else { own_height };
        let begun = self.begin(style, x, y, width);
        // The dots that tell a sender their mail was read.
        let dot = inner <= 2.5 || height <= 2.5;
        if !dot && !style.hidden && !address.is_empty() {
            let shape = Shape::Picture { address: address.into(), alt: alt.into(), radius: style.radius };
            self.emit(x + sides[3], y + sides[0], inner, height, shape, boxed.link, style.opacity);
        }
        let height = height + sides[0] + sides[2];
        self.finish(begun, height);
        Laid { height, baseline: Some(height) }
    }

    /// Blocks under one another, with what floats beside them.
    fn blocks(&mut self, children: &[Boxed], style: &Style, x: f32, y: f32, width: f32, first_through: bool, last_through: bool) -> Laid {
        let mut at = y;
        // The margin over the next one, which joins that under the one before.
        let mut margin = 0_f32;
        let mut laid = Laid::default();
        // What floats now: how far in from each side, and down to where.
        let (mut left, mut right, mut bottom, mut row) = (0_f32, 0_f32, y, y);
        for (index, child) in children.iter().enumerate() {
            if child.style.float != Float::None {
                let margins = child.style.margins(width);
                let (_, wide) = self.place(child, width, Align::Start);
                let whole = wide + margins[1] + margins[3];
                if left + right == 0. {
                    row = at + margin.max(0.);
                }
                if left + right > 0. && left + right + whole > width + 0.5 {
                    (left, right, row) = (0., 0., bottom);
                }
                let from = if child.style.float == Float::Left { left } else { width - right - whole };
                let result = self.block(child, x + from + margins[3], row + margins[0], wide, false);
                bottom = bottom.max(row + margins[0] + result.height + margins[2]);
                if child.style.float == Float::Left {
                    left += whole;
                } else {
                    right += whole;
                }
                continue;
            }
            let mut room = width;
            let mut from = 0.;
            if left + right > 0. {
                let (least, _) = self.widths(child);
                let beside = width - left - right;
                if child.style.clears || at >= bottom || least > beside || beside < 60. {
                    // Under what floats.
                    at = at.max(bottom);
                    (left, right) = (0., 0.);
                } else {
                    (room, from) = (beside, left);
                }
            }
            let (top, under) = (Self::outer_margin(child, 0, room), Self::outer_margin(child, 2, room));
            let joined = join(margin, top);
            if !(index == 0 && first_through) {
                at += joined;
            }
            let (place, wide) = self.place(child, room, style.places);
            let result = self.block(child, x + from + place, at, wide, true);
            if let Some(baseline) = result.baseline {
                laid.baseline = Some(at + baseline - y);
            }
            at += result.height;
            // An empty box's margins join through it.
            margin = if result.height == 0. { join(joined, under) } else { under };
            if result.height == 0. && !(index == 0 && first_through) {
                at -= joined;
            }
        }
        if !last_through {
            at += margin.max(0.);
        }
        at = at.max(if left + right > 0. { bottom } else { at });
        laid.height = (at - y).max(0.);
        laid
    }

    /// Blocks in columns, about as tall as one another. None is split between two.
    fn in_columns(&mut self, children: &[Boxed], style: &Style, x: f32, y: f32, width: f32) -> Laid {
        let count = style.columns;
        let wide = ((width - style.gap * (count - 1) as f32) / count as f32).max(1.);
        let from = self.items.len();
        let mut heights = Vec::with_capacity(children.len());
        let mut ends = Vec::with_capacity(children.len());
        for child in children {
            heights.push(self.blocks(std::slice::from_ref(child), style, x, y, wide, false, false).height);
            ends.push(self.items.len());
        }
        let even = heights.iter().sum::<f32>() / count as f32;
        let (mut column, mut at, mut tallest) = (0, 0., 0_f32);
        let mut start = from;
        for (height, end) in heights.into_iter().zip(ends) {
            // Into the next one, once this has its share.
            if at > 0. && at + height / 2. > even && column + 1 < count {
                (column, at) = (column + 1, 0.);
            }
            for item in &mut self.items[start..end] {
                item.x += column as f32 * (wide + style.gap);
                item.y += at;
            }
            at += height;
            tallest = tallest.max(at);
            start = end;
        }
        Laid { height: tallest, baseline: None }
    }

    /// Boxes side by side.
    fn flex(&mut self, children: &[Boxed], style: &Style, x: f32, y: f32, width: f32) -> Laid {
        let margins: Vec<f32> = children
            .iter()
            .map(|child| child.style.margins(width))
            .map(|margins| margins[1] + margins[3])
            .collect();
        let gaps = style.gap * children.len().saturating_sub(1) as f32 + margins.iter().sum::<f32>();
        let bounds: Vec<(f32, f32)> = children.iter().map(|child| self.widths(child)).collect();
        let mut widths: Vec<f32> = children
            .iter()
            .zip(&bounds)
            .map(|(child, (_, most))| {
                let sides = child.style.padded(width);
                let around = sides[1] + sides[3];
                let given = child.style.outer(child.style.width, width, around).unwrap_or(*most);
                child.style.bounded(given, width, around)
            })
            .collect();
        let free = width - gaps - widths.iter().sum::<f32>();
        if free < 0. {
            // Each gives up as much of what it can spare.
            let spare: f32 = widths.iter().zip(&bounds).map(|(width, (least, _))| (width - least).max(0.)).sum();
            let share = if spare > 0. { (-free / spare).min(1.) } else { 0. };
            for (width, (least, _)) in widths.iter_mut().zip(&bounds) {
                *width -= (*width - least).max(0.) * share;
            }
        } else {
            let growing = children.iter().filter(|child| child.style.grows).count();
            for (width, child) in widths.iter_mut().zip(children) {
                if child.style.grows {
                    *width += free / growing as f32;
                }
            }
        }
        let left = (width - gaps - widths.iter().sum::<f32>()).max(0.);
        let (mut at, between) = match style.justify {
            _ if style.spread && children.len() > 1 => (0., left / (children.len() - 1) as f32),
            Align::Center => (left / 2., 0.),
            Align::Right => (left, 0.),
            _ => (0., 0.),
        };
        let mut placed = Vec::new();
        let mut laid = Laid::default();
        for (child, wide) in children.iter().zip(&widths) {
            let margins = child.style.margins(width);
            let from = self.items.len();
            let result = self.block(child, x + at + margins[3], y + margins[0], *wide, false);
            let height = result.height + margins[0] + margins[2];
            placed.push((from, height));
            laid.height = laid.height.max(height);
            laid.baseline = laid.baseline.or(result.baseline.map(|baseline| baseline + margins[0]));
            at += wide + margins[1] + margins[3] + style.gap + between;
        }
        // The last first, as each shifts all after it.
        for (index, (from, height)) in placed.iter().enumerate() {
            let to = placed.get(index + 1).map_or(self.items.len(), |(next, _)| *next);
            let down = lower(style.vertical, laid.height - height);
            for item in &mut self.items[*from..to] {
                item.y += down;
            }
        }
        laid
    }

    // --- Tables ---

    /// What each column could be, from its cells.
    fn columns(&self, table: &Table<'_>) -> Vec<Column> {
        let mut columns = vec![Column::default(); table.columns];
        let sizes = |cell: &Boxed| {
            let (least, most) = self.widths(cell);
            let sides = cell.style.padded(0.);
            let given = cell.style.width.filter(|width| *width != Length::default());
            let share = given.filter(|width| width.share > 0.).map(|width| width.share.min(1.));
            let fixed = given.filter(|width| width.share == 0.).map(|width| {
                cell.style.outer(Some(width), 0., sides[1] + sides[3]).unwrap_or(0.)
            });
            // `widths` takes a given width as it is, and here it gives way to what doesn't fit.
            let own = if fixed.is_some() { self.content_least(cell) } else { least };
            (own.max(if fixed.is_some() { 0. } else { least }), most.max(own), fixed.map(|fixed| fixed.max(own)), share)
        };
        for cell in table.cells.iter().filter(|cell| cell.wide == 1) {
            let (least, most, fixed, share) = sizes(cell.boxed);
            let column = &mut columns[cell.column];
            column.least = column.least.max(least);
            column.most = column.most.max(most);
            if let Some(fixed) = fixed {
                column.fixed = Some(column.fixed.unwrap_or(0.).max(fixed));
            }
            if let Some(share) = share {
                column.share = Some(column.share.unwrap_or(0.).max(share));
            }
        }
        // Those over several, the least wide first: what they need more goes to their columns.
        let mut wide: Vec<&Cell<'_>> = table.cells.iter().filter(|cell| cell.wide > 1).collect();
        wide.sort_by_key(|cell| cell.wide);
        for cell in wide {
            let (least, most, fixed, share) = sizes(cell.boxed);
            let gaps = table.spacing * (cell.wide - 1) as f32;
            let within = &mut columns[cell.column..cell.column + cell.wide];
            let spread = |within: &mut [Column], need: f32, of: fn(&mut Column) -> &mut f32| {
                let have: f32 = within.iter_mut().map(|column| *of(column)).sum();
                let more = need - gaps - have;
                if more <= 0. {
                    return;
                }
                // To those that weren't told how wide to be, if there are any.
                let free = within.iter().filter(|column| column.fixed.is_none() && column.share.is_none()).count();
                let whole: f32 = within
                    .iter()
                    .filter(|column| free == 0 || (column.fixed.is_none() && column.share.is_none()))
                    .map(|column| column.most)
                    .sum();
                let count = if free == 0 { within.len() } else { free };
                for column in within.iter_mut() {
                    if free == 0 || (column.fixed.is_none() && column.share.is_none()) {
                        let part = if whole > 0. { column.most / whole } else { 1. / count as f32 };
                        *of(column) += more * part;
                    }
                }
            };
            spread(within, most.max(fixed.unwrap_or(0.)), |column| &mut column.most);
            spread(within, least, |column| &mut column.least);
            if let Some(share) = share {
                let have: f32 = within.iter().filter_map(|column| column.share).sum();
                let without = within.iter().filter(|column| column.share.is_none()).count();
                if share > have && without > 0 {
                    for column in within.iter_mut().filter(|column| column.share.is_none() && column.fixed.is_none()) {
                        column.share = Some((share - have) / without as f32);
                    }
                }
            }
        }
        for column in &mut columns {
            column.most = column.most.max(column.least);
        }
        columns
    }

    /// The narrowest a cell's content can be, whatever width it was given.
    fn content_least(&self, cell: &Boxed) -> f32 {
        let sides = cell.style.padded(0.);
        let within = match &cell.content {
            Content::Blocks(children) => children
                .iter()
                .map(|child| {
                    let margins = child.style.margins(0.);
                    self.widths(child).0 + margins[1] + margins[3]
                })
                .fold(0., f32::max),
            Content::Lines(lines) => self.lines_widths(lines).0,
            _ => return self.widths(cell).0,
        };
        within + sides[1] + sides[3]
    }

    fn table(&mut self, rows: &[Boxed], style: &Style, x: f32, y: f32, width: f32, height: Option<f32>) -> Laid {
        let table = Table::new(rows, style);
        if table.columns == 0 {
            return Laid::default();
        }
        let widths = share_out(&self.columns(&table), (width - table.gaps()).max(0.));
        let mut lefts = vec![0.; table.columns + 1];
        for (at, wide) in widths.iter().enumerate() {
            lefts[at + 1] = lefts[at] + wide + table.spacing;
        }
        let rtl = style.right_to_left;
        // Every cell where it would be in a first row, to know how tall each is.
        let mut heights = vec![0_f32; table.rows.len()];
        for (at, row) in table.rows.iter().enumerate() {
            heights[at] = row.style.height.filter(|length| length.share == 0.).map_or(0., |length| length.pixels);
        }
        let mut placed: Vec<(Range<usize>, f32, Option<f32>)> = Vec::new();
        let begun: Vec<Option<usize>> = table
            .rows
            .iter()
            .map(|row| {
                let whole = lefts[table.columns] - table.spacing;
                self.begin(&row.style, x + table.spacing, y, whole)
            })
            .collect();
        for cell in &table.cells {
            let wide = lefts[cell.column + cell.wide] - lefts[cell.column] - table.spacing;
            let from = self.items.len();
            let left = if rtl { lefts[table.columns] - lefts[cell.column] - wide - table.spacing } else { lefts[cell.column] };
            let laid = self.cell(cell, x + table.spacing + left, y, wide);
            placed.push((from..self.items.len(), laid.height, laid.baseline));
            if cell.tall == 1 {
                heights[cell.row] = heights[cell.row].max(laid.height);
            }
        }
        for (cell, (_, tall, _)) in table.cells.iter().zip(&placed) {
            if cell.tall > 1 {
                let gaps = table.spacing * (cell.tall - 1) as f32;
                let have: f32 = heights[cell.row..cell.row + cell.tall].iter().sum();
                if *tall > have + gaps {
                    heights[cell.row + cell.tall - 1] += tall - have - gaps;
                }
            }
        }
        // Taller than it needs to be, its rows share that.
        let gaps = table.spacing * (heights.len() + 1) as f32;
        if let Some(height) = height {
            let more = height - gaps - heights.iter().sum::<f32>();
            let whole: f32 = heights.iter().sum();
            if more > 0. {
                let count = heights.len() as f32;
                for row in &mut heights {
                    *row += more * if whole > 0. { *row / whole } else { 1. / count };
                }
            }
        }
        let mut tops = vec![table.spacing; heights.len() + 1];
        for (at, tall) in heights.iter().enumerate() {
            tops[at + 1] = tops[at] + tall + table.spacing;
        }
        for (at, begun) in begun.into_iter().enumerate() {
            if let Some(item) = begun {
                self.items[item].y = y + tops[at];
                self.items[item].height = heights[at];
            }
        }
        let mut laid = Laid { height: tops[heights.len()], baseline: None };
        for (cell, (items, tall, baseline)) in table.cells.iter().zip(placed) {
            let room = tops[cell.row + cell.tall] - tops[cell.row] - table.spacing;
            let down = match cell.boxed.style.vertical {
                Vertical::Baseline | Vertical::By(_) => 0.,
                vertical => lower(vertical, room - tall),
            };
            let own = cell.background;
            for at in items.clone() {
                self.items[at].y += tops[cell.row];
                // Its color fills it; what's in it goes where it's told to.
                if own && at == items.start {
                    self.items[at].height = room;
                } else {
                    self.items[at].y += down;
                }
            }
            if cell.row == 0 && laid.baseline.is_none() {
                laid.baseline = baseline.map(|baseline| baseline + tops[0] + down);
            }
        }
        laid
    }

    /// One cell, with the borders it shares drawn once.
    fn cell(&mut self, cell: &Cell<'_>, x: f32, y: f32, width: f32) -> Laid {
        let boxed = cell.boxed;
        if !cell.sheds {
            return self.block(boxed, x, y, width, false);
        }
        // Drawn by the cells before it.
        let mut style = boxed.style.clone();
        if cell.column > 0 {
            style.border[3] = Border { width: 0., ..style.border[3] };
        }
        if cell.row > 0 {
            style.border[0] = Border { width: 0., ..style.border[0] };
        }
        let sides = style.padded(width);
        let begun = self.begin(&style, x, y, width);
        let inner = (width - sides[1] - sides[3]).max(0.);
        let laid = match &boxed.content {
            Content::Blocks(children) if style.columns > 1 => {
                self.in_columns(children, &style, x + sides[3], y + sides[0], inner)
            }
            Content::Blocks(children) => self.blocks(children, &style, x + sides[3], y + sides[0], inner, false, false),
            Content::Lines(lines) => self.lines(lines, &style, x + sides[3], y + sides[0], inner),
            _ => Laid::default(),
        };
        let given = style.outer(style.height.filter(|height| height.share == 0.), 0., sides[0] + sides[2]).unwrap_or(0.);
        let height = (laid.height + sides[0] + sides[2]).max(given);
        self.finish(begun, height);
        Laid { height, baseline: laid.baseline.map(|baseline| baseline + sides[0]) }
    }

    // --- Lines ---

    /// The words of a text, each as far as a line may break. In `room`, boxes are as wide as they
    /// come out there.
    fn words(&self, text: &Text<'_>, room: Option<f32>) -> Vec<Word> {
        let mut words = Vec::new();
        let mut from = 0;
        for (to, opportunity) in linebreaks(&text.text) {
            let ends = opportunity == BreakOpportunity::Mandatory && text.text[..to].ends_with('\n');
            let mut word = Word { range: from..to, width: 0., least: 0., spaces: 0., ends, wraps: true };
            for piece in text.pieces_in(from..to) {
                match piece.kind {
                    Kind::Text(look) => {
                        word.wraps &= look.wraps;
                        let part = &text.text[piece.range.clone()];
                        let part = part.trim_end_matches('\n');
                        let width = self.measure.width(part, &look.font);
                        word.width += width;
                        word.least += width;
                        let solid = part.trim_end_matches(is_space);
                        // The spaces at its very end hang over the line's.
                        if solid.is_empty() {
                            word.spaces += width;
                        } else if solid.len() < part.len() {
                            word.spaces = width - self.measure.width(solid, &look.font);
                        } else {
                            word.spaces = 0.;
                        }
                    }
                    Kind::Box(boxed) => {
                        let margins = boxed.style.margins(room.unwrap_or(0.));
                        let (least, width) = match room {
                            Some(room) => (0., self.place(boxed, room, Align::Start).1),
                            None => self.widths(boxed),
                        };
                        word.width += width + margins[1] + margins[3];
                        word.least += least + margins[1] + margins[3];
                        word.spaces = 0.;
                    }
                }
            }
            word.least -= word.spaces;
            from = to;
            words.push(word);
        }
        words
    }

    /// Text and boxes in lines.
    fn lines(&mut self, inlines: &[Inline], style: &Style, x: f32, y: f32, width: f32) -> Laid {
        let text = Text::new(inlines);
        if text.text.is_empty() && text.mark.is_none() {
            return Laid::default();
        }
        // Without being told, a text that begins in Arabic goes the other way.
        let first = text.text.chars().find_map(|letter| match unicode_bidi::bidi_class(letter) {
            unicode_bidi::BidiClass::L => Some(false),
            unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => Some(true),
            _ => None,
        });
        let rtl = style.right_to_left || first == Some(true);
        let level = if rtl { Level::rtl() } else { Level::ltr() };
        let bidi = text.text.chars().any(|letter| letter >= '\u{590}').then(|| BidiInfo::new(&text.text, Some(level)));
        let align = match style.align {
            Align::Start if rtl => Align::Right,
            align => align,
        };
        let mut at = y;
        let mut laid = Laid::default();
        for line in self.wrap(&text, style, width) {
            let result = self.line(&text, line, bidi.as_ref(), rtl, align, style, x, at, width);
            laid.baseline = result.baseline.map(|baseline| at + baseline - y);
            at += result.height;
        }
        if let Some((mark, look)) = &text.mark {
            // In the room beside the text.
            let wide = self.measure.width(mark, &look.font);
            let (ascent, _) = self.measure.heights(&look.font);
            let gap = look.font.size * 0.5;
            let line = laid.baseline.filter(|_| at > y).map_or(look.line, |_| look.line);
            let place = if rtl { x + width + gap } else { x - gap - wide };
            let font = Font { underline: false, background: crate::value::Color::CLEAR, ..look.font.clone() };
            let (own_ascent, descent) = self.measure.heights(&font);
            let baseline = (line - (own_ascent + descent)) / 2. + ascent;
            self.emit(place, y, wide, line, Shape::Text { text: mark.clone(), font, baseline }, None, look.opacity);
            if at == y {
                at += line;
            }
        }
        laid.height = at - y;
        laid
    }

    /// Breaks a text into lines.
    fn wrap(&self, text: &Text<'_>, style: &Style, room: f32) -> Vec<Range<usize>> {
        let mut lines: Vec<Range<usize>> = Vec::new();
        let (mut from, mut wide) = (0, 0.);
        for word in self.words(text, Some(room)) {
            let solid = word.width - word.spaces;
            if wide > 0. && wide + solid > room + 0.1 && word.wraps {
                lines.push(from..word.range.start);
                (from, wide) = (word.range.start, 0.);
            }
            if solid > room + 0.1 && word.wraps && style.breaks_words && word.range.len() > 1 {
                // Longer than a line: it breaks where the line ends.
                let mut start = word.range.start;
                loop {
                    let end = self.fits(text, start..word.range.end, room);
                    if end >= word.range.end {
                        break;
                    }
                    lines.push(from..end);
                    (from, start) = (end, end);
                }
                wide = self.part_width(text, start..word.range.end);
            } else {
                wide += word.width;
            }
            if word.ends {
                lines.push(from..word.range.end);
                (from, wide) = (word.range.end, 0.);
            }
        }
        if from < text.text.len() {
            lines.push(from..text.text.len());
        }
        lines
    }

    /// How far a text goes before it's wider than the room: a letter at least.
    fn fits(&self, text: &Text<'_>, range: Range<usize>, room: f32) -> usize {
        let letter = |at: usize| text.text.ceil_char_boundary(at.min(range.end));
        let mut good = letter(range.start + 1);
        // As far again each time, then between the last that fit and the first that didn't: a
        // word without end isn't measured whole for each of its lines.
        let mut step = 32;
        let mut bad = loop {
            let end = letter(good + step);
            if self.part_width(text, range.start..end) > room + 0.1 {
                break end;
            }
            good = end;
            if end >= range.end {
                return end;
            }
            step *= 2;
        };
        while good < bad {
            let middle = letter(good + (bad - good) / 2);
            if middle >= bad || middle <= good {
                // Next to one another.
                let next = letter(good + 1);
                if next < bad && self.part_width(text, range.start..next) <= room + 0.1 {
                    good = next;
                    continue;
                }
                break;
            }
            if self.part_width(text, range.start..middle) > room + 0.1 {
                bad = middle;
            } else {
                good = middle;
            }
        }
        good
    }

    fn part_width(&self, text: &Text<'_>, range: Range<usize>) -> f32 {
        text.pieces_in(range)
            .map(|piece| match piece.kind {
                Kind::Text(look) => self.measure.width(text.text[piece.range].trim_end_matches('\n'), &look.font),
                Kind::Box(boxed) => self.widths(boxed).1,
            })
            .sum()
    }

    /// Lays out one line. Gives its height, and its baseline from its top.
    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        text: &Text<'_>,
        mut line: Range<usize>,
        bidi: Option<&BidiInfo<'_>>,
        rtl: bool,
        align: Align,
        style: &Style,
        x: f32,
        y: f32,
        width: f32,
    ) -> Laid {
        let shown = &text.text[line.clone()];
        // What hangs over the end isn't drawn.
        let solid = shown.trim_end_matches(is_space);
        let whole = line.clone();
        line.end = line.start + solid.len();
        // The parts of it from left to right, as they're read in each direction.
        let mut parts: Vec<Range<usize>> = Vec::new();
        match bidi {
            Some(bidi) if !line.is_empty() => {
                let paragraph = bidi.paragraphs.iter().find(|paragraph| paragraph.range.contains(&line.start));
                if let Some(paragraph) = paragraph {
                    let end = line.end.min(paragraph.range.end);
                    let (levels, runs) = bidi.visual_runs(paragraph, line.start..end);
                    for run in runs {
                        let mut within: Vec<_> = text.pieces_in(run.clone()).map(|piece| piece.range).collect();
                        if levels[run.start].is_rtl() {
                            within.reverse();
                        }
                        parts.extend(within);
                    }
                }
            }
            _ => parts.extend(text.pieces_in(line.clone()).map(|piece| piece.range)),
        }

        // How far up and down it goes from its baseline: at least as its box's own text would.
        let extent = |font: &Font, tall: f32| {
            let (ascent, descent) = self.measure.heights(font);
            let lead = (tall - ascent - descent) / 2.;
            (ascent + lead, descent + lead)
        };
        let (mut up, mut down) = extent(&style.font, style.line());
        let hidden = |look: &Look| look.font.size < 0.5;
        // Only what's hidden: no line at all.
        if text.pieces_in(whole.clone()).all(|piece| matches!(piece.kind, Kind::Text(look) if hidden(look))) && !whole.is_empty() {
            (up, down) = (0., 0.);
        }
        enum Part<'a> {
            Text(Range<usize>, &'a Rc<Look>, f32, f32),
            Box(usize, usize, Laid, [f32; 4], f32, Vertical, f32),
        }
        let mut placed: Vec<Part<'_>> = Vec::new();
        let mut wide = 0.;
        // Those that go to the line's top or bottom don't set where its baseline is.
        let mut tallest = 0_f32;
        for look in text.pieces_in(whole).filter_map(|piece| match piece.kind {
            Kind::Text(look) => Some(look),
            Kind::Box(_) => None,
        }) {
            if !hidden(look) {
                let raised = if let Vertical::By(raised) = look.vertical { raised } else { 0. };
                let (above, below) = extent(&look.font, look.line);
                (up, down) = (up.max(above + raised), down.max(below - raised));
            }
        }
        for range in parts {
            let Some(piece) = text.pieces_in(range).next() else {
                continue;
            };
            match piece.kind {
                Kind::Text(look) => {
                    let part = text.text[piece.range.clone()].trim_end_matches('\n');
                    let long = self.measure.width(part, &look.font);
                    let raised = if let Vertical::By(raised) = look.vertical { raised } else { 0. };
                    if !hidden(look) {
                        placed.push(Part::Text(piece.range, look, wide, raised));
                        wide += long;
                    }
                }
                Kind::Box(boxed) => {
                    let margins = boxed.style.margins(width);
                    let (_, own) = self.place(boxed, width, Align::Start);
                    let from = self.items.len();
                    let result = self.block(boxed, wide + margins[3], margins[0], own, false);
                    let tall = result.height + margins[0] + margins[2];
                    let base = match boxed.content {
                        Content::Picture { .. } => tall,
                        _ => result.baseline.map_or(tall, |baseline| baseline + margins[0]),
                    };
                    let half = self.measure.heights(&style.font).0 * 0.3;
                    match boxed.style.vertical {
                        Vertical::Baseline => (up, down) = (up.max(base), down.max(tall - base)),
                        Vertical::By(raised) => (up, down) = (up.max(base + raised), down.max(tall - base - raised)),
                        Vertical::Middle => (up, down) = (up.max(tall / 2. + half), down.max(tall / 2. - half)),
                        Vertical::Top | Vertical::Bottom => tallest = tallest.max(tall),
                    }
                    placed.push(Part::Box(from, self.items.len(), result, margins, tall, boxed.style.vertical, base));
                    wide += own + margins[1] + margins[3];
                }
            }
        }
        // A line that ends with nothing in it is as tall as its text.
        if up + down < tallest {
            down = tallest - up;
        }
        let height = (up + down).max(0.);
        let free = width - wide;
        let from = match align {
            Align::Center => (free / 2.).max(0.),
            Align::Right => free.max(if rtl { free } else { 0. }),
            _ => 0.,
        };
        for part in placed {
            match part {
                Part::Text(range, look, left, raised) => {
                    let shown = text.text[range].trim_end_matches('\n');
                    if look.hidden || shown.is_empty() {
                        continue;
                    }
                    let (ascent, descent) = self.measure.heights(&look.font);
                    let long = self.measure.width(shown, &look.font);
                    // As tall as its own letters, where its baseline is.
                    let shape = Shape::Text { text: shown.into(), font: look.font.clone(), baseline: ascent };
                    self.emit(x + from + left, y + up - raised - ascent, long, ascent + descent, shape, look.link, look.opacity);
                }
                Part::Box(start, end, _, _, tall, vertical, base) => {
                    let half = self.measure.heights(&style.font).0 * 0.3;
                    let top = match vertical {
                        Vertical::Baseline => up - base,
                        Vertical::By(raised) => up - base - raised,
                        Vertical::Middle => up - tall / 2. - half,
                        Vertical::Top => 0.,
                        Vertical::Bottom => height - tall,
                    };
                    for item in &mut self.items[start..end] {
                        item.x += x + from;
                        item.y += y + top;
                    }
                }
            }
        }
        Laid { height, baseline: Some(up) }
    }
}

/// Two margins that meet: the bigger one, less what's below zero.
fn join(one: f32, other: f32) -> f32 {
    one.max(other).max(0.) + one.min(other).min(0.)
}

fn lower(vertical: Vertical, free: f32) -> f32 {
    match vertical {
        Vertical::Middle => (free / 2.).max(0.),
        Vertical::Bottom => free.max(0.),
        _ => 0.,
    }
}

// --- A table's parts ---

#[derive(Clone, Default)]
struct Column {
    least: f32,
    most: f32,
    fixed: Option<f32>,
    share: Option<f32>,
}

struct Cell<'a> {
    boxed: &'a Boxed,
    row: usize,
    column: usize,
    wide: usize,
    tall: usize,
    /// It leaves the borders between it and those before to them.
    sheds: bool,
    /// Its own look is drawn, before what's in it.
    background: bool,
}

struct Table<'a> {
    rows: Vec<&'a Boxed>,
    cells: Vec<Cell<'a>>,
    columns: usize,
    spacing: f32,
}

impl<'a> Table<'a> {
    fn new(rows: &'a [Boxed], style: &Style) -> Self {
        let mut cells = Vec::new();
        // Until which row each column is taken by a cell from above.
        let mut taken: Vec<usize> = Vec::new();
        for (row, boxed) in rows.iter().enumerate() {
            let Content::Blocks(within) = &boxed.content else {
                continue;
            };
            let mut column = 0;
            for cell in within {
                while taken.get(column).is_some_and(|until| *until > row) {
                    column += 1;
                }
                let (wide, tall) = cell.style.spans;
                let tall = tall.clamp(1, rows.len() - row);
                let wide = wide.clamp(1, 100);
                if column + wide > 200 {
                    break;
                }
                if taken.len() < column + wide {
                    taken.resize(column + wide, 0);
                }
                for until in &mut taken[column..column + wide] {
                    *until = row + tall;
                }
                let own = &cell.style;
                let background = !own.hidden
                    && (!own.background.is_clear()
                        || own.gradient.is_some()
                        || own.picture.is_some()
                        || own.border.iter().enumerate().any(|(side, border)| {
                            let shed = style.collapses && ((side == 3 && column > 0) || (side == 0 && row > 0));
                            !shed && border.width > 0. && !border.color.is_clear()
                        }));
                cells.push(Cell { boxed: cell, row, column, wide, tall, sheds: style.collapses, background });
                column += wide;
            }
        }
        Self {
            rows: rows.iter().collect(),
            cells,
            columns: taken.len(),
            spacing: if style.collapses { 0. } else { style.spacing },
        }
    }

    fn gaps(&self) -> f32 {
        if self.columns == 0 { 0. } else { self.spacing * (self.columns + 1) as f32 }
    }
}

/// Shares a table's width out among its columns, as browsers do.
fn share_out(columns: &[Column], room: f32) -> Vec<f32> {
    let mut widths: Vec<f32> = columns.iter().map(|column| column.least).collect();
    let mut left = room - widths.iter().sum::<f32>();
    if left <= 0. {
        return widths;
    }
    // First to those that ask for a share, then to those that ask for a width, then to the rest up
    // to what they could use.
    let mut give = |wanted: &dyn Fn(&Column) -> Option<f32>, left: &mut f32| {
        let more: Vec<f32> = columns
            .iter()
            .zip(&widths)
            .map(|(column, width)| wanted(column).map_or(0., |wanted| (wanted - width).max(0.)))
            .collect();
        let whole: f32 = more.iter().sum();
        if whole > 0. {
            let part = (*left / whole).min(1.);
            for (width, more) in widths.iter_mut().zip(&more) {
                *width += more * part;
            }
            *left -= whole * part;
        }
    };
    give(&|column| column.share.map(|share| share * room), &mut left);
    give(&|column| column.fixed.filter(|_| column.share.is_none()), &mut left);
    give(&|column| (column.share.is_none() && column.fixed.is_none()).then_some(column.most), &mut left);
    if left > 0.01 {
        // And what's still left, to those that didn't say how wide they are.
        let kinds: [fn(&Column) -> bool; 3] = [
            |column| column.share.is_none() && column.fixed.is_none(),
            |column| column.share.is_none(),
            |_| true,
        ];
        for kind in kinds {
            let chosen: Vec<usize> = (0..columns.len()).filter(|at| kind(&columns[*at])).collect();
            // Empty columns stay so, if there are others.
            let whole: f32 = chosen.iter().map(|at| columns[*at].most.max(widths[*at])).sum();
            if chosen.is_empty() {
                continue;
            }
            for at in &chosen {
                let part = if whole > 0. { columns[*at].most.max(widths[*at]) / whole } else { 1. / chosen.len() as f32 };
                widths[*at] += left * part;
            }
            break;
        }
    }
    widths
}

// --- A text's parts ---

/// Lines' content as one text, a box standing in it as one character.
struct Text<'a> {
    text: String,
    pieces: Vec<Piece<'a>>,
    /// What stands before a list's item.
    mark: Option<(String, Rc<Look>)>,
}

#[derive(Clone)]
struct Piece<'a> {
    range: Range<usize>,
    kind: Kind<'a>,
}

#[derive(Clone, Copy)]
enum Kind<'a> {
    Text(&'a Rc<Look>),
    Box(&'a Boxed),
}

struct Word {
    range: Range<usize>,
    /// With the spaces after it, and how wide those are.
    width: f32,
    spaces: f32,
    /// How narrow it could be, its boxes as narrow as they go.
    least: f32,
    /// The line ends with it.
    ends: bool,
    wraps: bool,
}

impl<'a> Text<'a> {
    fn new(inlines: &'a [Inline]) -> Self {
        let mut text = Self { text: String::new(), pieces: Vec::new(), mark: None };
        // Whether a space now would only be another one, or at a line's start.
        let mut spaced = true;
        for inline in inlines {
            let from = text.text.len();
            let kind = match inline {
                Inline::Text { text: written, look } => {
                    if let Some(mark) = written.strip_prefix(MARK) {
                        text.mark = Some((mark.into(), look.clone()));
                        continue;
                    }
                    if look.keeps_spaces {
                        text.text.push_str(&written.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    "));
                        spaced = false;
                    } else {
                        for letter in written.chars() {
                            if is_space(letter) {
                                if !spaced {
                                    text.text.push(' ');
                                }
                                spaced = true;
                            } else if letter != '\u{fffc}' {
                                text.text.push(letter);
                                spaced = false;
                            }
                        }
                    }
                    Kind::Text(look)
                }
                Inline::Break(look) => {
                    text.text.push('\n');
                    spaced = true;
                    Kind::Text(look)
                }
                Inline::Box(boxed) => {
                    text.text.push('\u{fffc}');
                    spaced = false;
                    Kind::Box(boxed)
                }
            };
            if text.text.len() > from {
                text.pieces.push(Piece { range: from..text.text.len(), kind });
            }
        }
        // Only spaces, that would all collapse.
        if text.text.trim_matches(' ').is_empty() && !text.pieces.iter().any(|piece| matches!(piece.kind, Kind::Text(look) if look.keeps_spaces)) {
            text.text.clear();
            text.pieces.clear();
        }
        text
    }

    /// The pieces in a range, each cut to it.
    fn pieces_in(&self, range: Range<usize>) -> impl Iterator<Item = Piece<'a>> + '_ {
        let first = self.pieces.partition_point(|piece| piece.range.end <= range.start);
        self.pieces[first..].iter().take_while(move |piece| piece.range.start < range.end).map(move |piece| Piece {
            range: piece.range.start.max(range.start)..piece.range.end.min(range.end),
            kind: piece.kind,
        })
    }
}
