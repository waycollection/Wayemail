//! Draws messages laid out by `wayemail-html`: real text, links that open, pictures.

use crate::{
    fonts,
    pictures::Pictures,
    tip::link_tip,
    window::{EDGE, Mail, Opened},
};
use palette::IntoColor as _;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};
use wayemail_html::{Color, Font, Item, Measure, Message, Page, Shape};
use wayemail_sync::Readable;
use waykit::{
    ActiveTheme as _, AnyElement, App, Context, Div, FontStyle, FontWeight, Hsla, IntoElement, ObjectFit, Rgba,
    SharedString, StrikethroughStyle, StyledText, TextRun, UnderlineStyle, Window, WindowTextSystem, div, img,
    linear_color_stop, linear_gradient,
    prelude::*,
    px,
};

/// The room around a message that has none of its own.
const ROOM: f32 = 16.;

/// A message as it's shown: its text, and what its HTML came to.
pub struct Body {
    pub readable: Readable,
    pub message: Option<Message>,
}

impl Body {
    pub fn read(raw: &[u8]) -> Self {
        let readable = wayemail_sync::readable(raw);
        let message = readable.html.as_deref().map(Message::read);
        Self { readable, message }
    }
}

/// A message laid out, for as long as nothing it depends on changes.
pub struct Laid {
    /// The width it was laid out in, how big, whether it's dark, and which pictures there were.
    key: (u32, u32, bool, usize),
    pub page: Rc<Page>,
    /// It says nothing about its looks, so it's shown in ours.
    pub plain: bool,
}

/// Which of the wanted fonts there are, and how wide things in them are.
#[derive(Default)]
pub struct Fonts {
    installed: HashMap<String, SharedString>,
    chosen: RefCell<HashMap<Rc<str>, SharedString>>,
    widths: RefCell<HashMap<(u64, String), f32>>,
}

impl Fonts {
    pub fn new(cx: &App) -> Self {
        let installed = cx.text_system().all_font_names().into_iter().map(|name| (name.to_lowercase(), name.into())).collect();
        Self { installed, ..Default::default() }
    }

    /// The first of the families written that's installed, or one of the kind.
    fn family(&self, families: &Rc<str>) -> SharedString {
        if let Some(known) = self.chosen.borrow().get(families) {
            return known.clone();
        }
        let first = |names: &[&str]| names.iter().find_map(|name| self.installed.get(*name).cloned());
        let mut chosen = None;
        for name in families.split(',') {
            let name = name.trim().trim_matches(['"', '\'']).to_lowercase();
            chosen = match name.as_str() {
                "monospace" | "courier" | "courier new" | "consolas" | "menlo" | "monaco" => {
                    first(&["sf mono", "jetbrains mono", "noto sans mono", "dejavu sans mono", "liberation mono"])
                }
                "serif" | "times" | "times new roman" | "georgia" | "cambria" | "garamond" => {
                    first(&[&name, "new york", "noto serif", "liberation serif", "dejavu serif"])
                }
                "sans-serif" | "arial" | "helvetica" | "helvetica neue" | "system-ui" | "-apple-system" | "segoe ui"
                | "roboto" | "blinkmacsystemfont" => Some(fonts::TEXT.into()),
                name => self.installed.get(name).cloned(),
            };
            if chosen.is_some() {
                break;
            }
        }
        let chosen = chosen.unwrap_or_else(|| fonts::TEXT.into());
        self.chosen.borrow_mut().insert(families.clone(), chosen.clone());
        chosen
    }

    fn font(&self, font: &Font) -> waykit::Font {
        let mut family = self.family(&font.families);
        if family == fonts::TEXT && font.size >= 20. {
            family = fonts::DISPLAY.into();
        }
        waykit::Font {
            family,
            weight: FontWeight(f32::from(font.weight)),
            style: if font.italic { FontStyle::Italic } else { FontStyle::Normal },
            ..fonts::ui()
        }
    }

    fn run(&self, text: &str, font: &Font, color: Hsla) -> TextRun {
        TextRun {
            len: text.len(),
            font: self.font(font),
            color,
            background_color: (!font.background.is_clear()).then(|| hsla(font.background)),
            underline: font.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(color), ..Default::default() }),
            strikethrough: font.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
            letter_spacing: (font.spacing != 0.).then(|| px(font.spacing)),
        }
    }
}

struct Measuring<'a> {
    fonts: &'a Fonts,
    text: Arc<WindowTextSystem>,
    pictures: &'a Pictures,
    body: &'a Readable,
    id: u64,
    zoom: f32,
}

impl Measuring<'_> {
    /// A font as big as it's drawn: letters aren't as wide at every size.
    fn drawn(&self, font: &Font) -> Font {
        Font { size: (font.size * self.zoom).max(0.1), spacing: font.spacing * self.zoom, ..font.clone() }
    }
}

impl Measure for Measuring<'_> {
    fn width(&self, text: &str, font: &Font) -> f32 {
        use std::hash::{Hash as _, Hasher as _};
        if text.is_empty() {
            return 0.;
        }
        let font = &self.drawn(font);
        let mut hasher = std::hash::DefaultHasher::new();
        (&font.families, font.size.to_bits(), font.weight, font.italic, font.spacing.to_bits()).hash(&mut hasher);
        let key = (hasher.finish(), text.to_owned());
        if let Some(width) = self.fonts.widths.borrow().get(&key) {
            return *width / self.zoom;
        }
        let run = self.fonts.run(text, font, Hsla::default());
        let width = f32::from(self.text.layout_line(text, px(font.size), &[run]).width);
        let mut widths = self.fonts.widths.borrow_mut();
        // Words come again and again, but not forever.
        if widths.len() > 60_000 {
            widths.clear();
        }
        widths.insert(key, width);
        width / self.zoom
    }

    fn heights(&self, font: &Font) -> (f32, f32) {
        let font = self.drawn(font);
        let id = self.text.resolve_font(&self.fonts.font(&font));
        let size = px(font.size);
        (f32::from(self.text.ascent(id, size)) / self.zoom, f32::from(self.text.descent(id, size)).abs() / self.zoom)
    }

    fn picture(&self, address: &str) -> Option<(f32, f32)> {
        let address = address_of(address, self.id, self.body)?;
        self.pictures.get(&address).map(|picture| (picture.width, picture.height))
    }
}

/// Where a picture is known by: its address, or for one that came with a message, that message and
/// its id there.
fn address_of(address: &str, message: u64, body: &Readable) -> Option<String> {
    match address.split_at_checked(4) {
        Some((scheme, id)) if scheme.eq_ignore_ascii_case("cid:") => {
            body.inline.iter().any(|(known, _)| known == id).then(|| format!("cid:{message}/{id}"))
        }
        _ => Some(address.to_owned()),
    }
}

fn hsla(color: Color) -> Hsla {
    rgba(color).into_color()
}

fn rgba(color: Color) -> Rgba {
    let [red, green, blue, alpha] = color.0.map(u32::from);
    waykit::rgba(red << 24 | green << 16 | blue << 8 | alpha)
}

fn is_remote(address: &str) -> bool {
    let start = address.get(..8).unwrap_or(address).to_ascii_lowercase();
    start.starts_with("http://") || start.starts_with("https://")
}

/// Whether a link's text names an address, and of another place than the link goes to.
pub fn misleads(shown: &str, address: &str) -> bool {
    /// Ends of names that are of a place, rather than of a file, in the middle of a sentence.
    const ENDS: [&str; 16] = ["com", "org", "net", "edu", "gov", "io", "co", "app", "dev", "info", "biz", "eu", "uk", "de", "eg", "me"];
    let host = |text: &str| -> Option<String> {
        let whole = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
        let host = url::Url::parse(&whole).ok()?.host_str()?.trim_start_matches("www.").to_lowercase();
        // A word isn't an address.
        (host.contains('.') && !text.contains('@')).then_some(host)
    };
    let Some(goes) = host(address) else {
        return false;
    };
    let words: Vec<&str> = shown.split_whitespace().map(|word| word.trim_matches(|letter: char| !letter.is_alphanumeric() && letter != '/')).collect();
    words.iter().any(|word| {
        let said = host(word).filter(|host| {
            let start = word.to_ascii_lowercase();
            words.len() == 1 || start.contains("://") || start.starts_with("www.") || host.rsplit('.').next().is_some_and(|end| ENDS.contains(&end))
        });
        said.is_some_and(|said| said != goes && !goes.ends_with(&format!(".{said}")) && !said.ends_with(&format!(".{goes}")))
    })
}

impl Mail {
    /// How wide a message can be in the reading pane.
    pub fn message_width(&self) -> f32 {
        let beside = match self.settings.layout {
            crate::settings::Layout::ReadingBelow => self.sidebar_width() + EDGE,
            crate::settings::Layout::SlimSidebar => self.sidebar_width() + self.list_width() + EDGE,
            crate::settings::Layout::ThreePanes => self.sidebar_width() + self.list_width() + 2. * EDGE,
        };
        (self.width - beside - 44.).max(120.)
    }

    /// Lays a message out, unless it is already, and asks for the pictures it may show.
    pub fn lay_out(&mut self, opened: &Opened, window: &mut Window, cx: &mut Context<Self>) -> Option<(Rc<Page>, bool, bool)> {
        let body = opened.body.clone()?;
        let message = body.message.as_ref()?;
        let msgid = opened.header.msgid;
        for (id, bytes) in &body.readable.inline {
            let address = format!("cid:{msgid}/{id}");
            if !self.pictures.is_known(&address) {
                let state = crate::pictures::read(bytes.clone()).map_or(crate::pictures::State::Failed, crate::pictures::State::Here);
                self.pictures.put(address, state);
            }
        }
        // Bigger, it has less room, as in a browser.
        let zoom = self.settings.message_zoom;
        let width = self.message_width() / zoom;
        let dark = cx.theme().is_dark && message.knows_dark();
        let key = (width as u32, zoom.to_bits(), dark, self.pictures.version);
        if self.laid.get(&msgid).is_none_or(|laid| laid.key != key) {
            let fonts = self.fonts.get_or_insert_with(|| Rc::new(Fonts::new(cx))).clone();
            let measuring = Measuring {
                fonts: &fonts,
                text: window.text_system().clone(),
                pictures: &self.pictures,
                body: &body.readable,
                id: msgid,
                zoom,
            };
            let font = Font {
                families: "sans-serif".into(),
                size: 14.,
                weight: 400,
                italic: false,
                color: if dark { Color::rgb(0xff_ff_ff) } else { Color::rgb(0x1f_1f_1f) },
                background: Color::CLEAR,
                underline: false,
                strike: false,
                spacing: 0.,
            };
            let mut page = message.lay_out(width, dark, &font, &measuring);
            // Text right at the edge: it counts on whoever shows it for room around it.
            let edge = page.items.iter().any(|item| matches!(item.shape, Shape::Text { .. }) && item.x < 6.);
            if edge {
                page = message.lay_out(width - 2. * ROOM, dark, &font, &measuring);
                page.width += 2. * ROOM;
                page.height += ROOM;
                for item in &mut page.items {
                    item.x += ROOM;
                    item.y += ROOM / 2.;
                }
            }
            page.scale(zoom);
            let plain = !dark && page.is_plain();
            self.laid.insert(msgid, Laid { key, page: Rc::new(page), plain });
        }
        let laid = self.laid.get(&msgid)?;
        let (page, plain) = (laid.page.clone(), laid.plain);
        // Those from the internet wait to be allowed.
        let mut wanted: HashSet<String> = HashSet::new();
        for item in &page.items {
            let address = match &item.shape {
                Shape::Picture { address, .. } => address,
                Shape::Box { picture: Some(address), .. } => address,
                _ => continue,
            };
            if is_remote(address) && !self.pictures.is_known(address) {
                wanted.insert(address.clone());
            }
        }
        let allowed = self.shows_pictures(opened);
        let blocked = !wanted.is_empty() && !allowed;
        if allowed {
            for address in wanted {
                self.fetch_picture(address, cx);
            }
        }
        Some((page, plain, blocked))
    }

    fn fetch_picture(&mut self, address: String, cx: &mut Context<Self>) {
        self.pictures.put(address.clone(), crate::pictures::State::Loading);
        cx.spawn(async move |this, cx| {
            let asked = address.clone();
            let (tell, told) = futures::channel::oneshot::channel();
            // Slow servers must not hold up what else is done in the background.
            std::thread::spawn(move || tell.send(crate::pictures::fetch(&asked)).ok());
            let picture = told.await.ok().flatten();
            this.update(cx, |this, cx| {
                let state = picture.map_or(crate::pictures::State::Failed, crate::pictures::State::Here);
                this.pictures.put(address, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A laid out message, as wide as it is. `ours`: in the window's own colors.
    pub fn page(&self, page: &Page, opened: &Opened, ours: bool, cx: &mut Context<Self>) -> Div {
        let Some(fonts) = &self.fonts else {
            return div();
        };
        let id = opened.header.msgid;
        // The message's place in the window: it's at the right in every layout.
        let (middle, width) = (self.width - 22. - self.message_width() / 2., self.message_width());
        let darken = ours && cx.theme().is_dark;
        let shade = |color: Color| if darken && !color.is_clear() { color.darkened() } else { color };
        let items = page.items.iter().enumerate().filter_map(|(at, item)| {
            let shown = self.item(fonts, item, id, opened, ours, &shade, cx)?;
            let Some(address) = item.link.and_then(|link| page.links.get(link as usize)) else {
                return Some(shown);
            };
            let words = match &item.shape {
                Shape::Text { text, .. } => text.clone(),
                _ => String::new(),
            };
            let (address, hint) = (address.clone(), address.clone());
            let link = div()
                .id(SharedString::from(format!("link-{id}-{at}")))
                .absolute()
                .left(px(item.x))
                .top(px(item.y))
                .w(px(item.width))
                .h(px(item.height))
                .on_click(cx.listener(move |this, _, _, cx| this.follow(&address, &words, cx)))
                .child(shown)
                // Over the text, which can be selected and says so with a pointer of its own.
                .child(div().absolute().inset_0().cursor_pointer());
            Some(link_tip(link, &hint, middle, width).into_any_element())
        });
        let background = shade(page.background);
        div()
            .relative()
            .w(px(page.width))
            .h(px(page.height))
            .when(!background.is_clear() && !(ours && page.background.brightness() > 0.97), |this| this.bg(rgba(background)))
            .children(items.collect::<Vec<_>>())
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        fonts: &Rc<Fonts>,
        item: &Item,
        id: u64,
        opened: &Opened,
        ours: bool,
        shade: &dyn Fn(Color) -> Color,
        cx: &App,
    ) -> Option<AnyElement> {
        // Within its link, a thing is at that one's corner.
        let place = |element: Div| {
            let (x, y) = if item.link.is_some() { (0., 0.) } else { (item.x, item.y) };
            element.absolute().left(px(x)).top(px(y)).w(px(item.width)).h(px(item.height)).opacity(item.opacity)
        };
        Some(match &item.shape {
            Shape::Text { text, font, .. } => {
                let color = hsla(shade(font.color));
                let shown = SharedString::from(text.clone());
                let mut font = font.clone();
                font.background = if ours { Color::CLEAR } else { font.background };
                let run = fonts.run(text, &font, color);
                place(div())
                    // A little room at the end, so that rounding never cuts a letter.
                    .w(px(item.width + 2.))
                    .text_size(px(font.size))
                    .line_height(px(item.height))
                    .whitespace_nowrap()
                    .text_selectable(true)
                    .child(StyledText::new(shown).with_runs(vec![run]))
                    .into_any_element()
            }
            Shape::Box { background, gradient, picture, border, radius } => {
                let limit = item.width.min(item.height) / 2.;
                let round = radius.map(|radius| px(radius.min(limit)));
                let white = ours && background.brightness() > 0.97;
                let mut element = place(div())
                    .rounded_tl(round[0])
                    .rounded_tr(round[1])
                    .rounded_br(round[2])
                    .rounded_bl(round[3]);
                if !background.is_clear() && !white {
                    element = element.bg(rgba(shade(*background)));
                }
                if let Some(gradient) = gradient {
                    element = element.bg(linear_gradient(
                        gradient.angle,
                        linear_color_stop(hsla(shade(gradient.from)), 0.),
                        linear_color_stop(hsla(shade(gradient.to)), 1.),
                    ));
                }
                if let Some(picture) = picture.as_ref().and_then(|picture| address_of(picture, id, &opened.body.as_ref()?.readable)) {
                    if let Some(picture) = self.pictures.get(&picture) {
                        element = element
                            .overflow_hidden()
                            .child(img(picture.image.clone()).size_full().object_fit(ObjectFit::Cover));
                    }
                }
                let [top, right, bottom, left] = *border;
                let seen = |border: wayemail_html::Border| if border.color.is_clear() { 0. } else { border.width };
                if [top, right, bottom, left].iter().all(|border| *border == top) && seen(top) > 0. {
                    element = element.border(px(top.width)).border_color(rgba(shade(top.color)));
                } else {
                    // Each side its own.
                    let line = |x: f32, y: f32, width: f32, height: f32, color: Color| {
                        div().absolute().left(px(x)).top(px(y)).w(px(width)).h(px(height)).bg(rgba(shade(color)))
                    };
                    let (width, height) = (item.width, item.height);
                    element = element
                        .when(seen(top) > 0., |this| this.child(line(0., 0., width, top.width, top.color)))
                        .when(seen(bottom) > 0., |this| this.child(line(0., height - bottom.width, width, bottom.width, bottom.color)))
                        .when(seen(left) > 0., |this| this.child(line(0., 0., left.width, height, left.color)))
                        .when(seen(right) > 0., |this| this.child(line(width - right.width, 0., right.width, height, right.color)));
                }
                element.into_any_element()
            }
            Shape::Picture { address, alt, radius } => {
                let limit = item.width.min(item.height) / 2.;
                let round = radius.map(|radius| px(radius.min(limit)));
                let found = address_of(address, id, &opened.body.as_ref()?.readable);
                let element = place(div()).rounded_tl(round[0]).rounded_tr(round[1]).rounded_br(round[2]).rounded_bl(round[3]);
                match found.and_then(|address| self.pictures.get(&address)) {
                    Some(picture) => element
                        .overflow_hidden()
                        .child(
                            img(picture.image.clone())
                                .size_full()
                                .rounded_tl(round[0])
                                .rounded_tr(round[1])
                                .rounded_br(round[2])
                                .rounded_bl(round[3])
                                .object_fit(ObjectFit::Fill),
                        )
                        .into_any_element(),
                    // Where it would be, and what it shows.
                    None => element
                        .overflow_hidden()
                        .border_1()
                        .border_color(cx.theme().separator)
                        .px_1()
                        .text_size(px(12.))
                        .text_color(waykit::rgb(0x8a_8a_8e))
                        .when(item.height >= 18., |this| this.child(div().truncate().child(alt.clone())))
                        .into_any_element(),
                }
            }
        })
    }

    /// Opens a link in the browser, after asking if it goes elsewhere than it says.
    pub fn follow(&mut self, address: &str, shown: &str, cx: &mut Context<Self>) {
        let scheme = address.split(':').next().unwrap_or_default().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel") {
            return;
        }
        if misleads(shown, address) {
            self.leaving = Some((shown.trim().to_owned(), address.to_owned()));
            return cx.notify();
        }
        if let Some((to, subject, text)) = crate::composer::mailto(address) {
            return self.write_with(to, subject, text, cx);
        }
        cx.open_url(address);
    }
}

/// Text with the addresses in it as links, for messages that are only text.
pub fn addresses(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("http") {
        let start = from + at;
        let rest = &text[start..];
        let known = rest.starts_with("http://") || rest.starts_with("https://");
        let end = rest.find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '"')).unwrap_or(rest.len());
        // What ends a sentence isn't the address's.
        let mut end = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '*', '_']).len();
        // Nor a bracket it doesn't open.
        while rest[..end].ends_with(')') && rest[..end].matches(')').count() > rest[..end].matches('(').count() {
            end -= 1;
        }
        if known && end > 8 {
            found.push(start..start + end);
        }
        from = start + end.max(4);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_found_in_text() {
        let links = |text: &str| -> Vec<String> { addresses(text).into_iter().map(|range| text[range].to_owned()).collect() };
        assert_eq!(links("See https://a.example/b?c=d. Or <http://x.example>, (https://w.example/a_(b))"), [
            "https://a.example/b?c=d",
            "http://x.example",
            "https://w.example/a_(b)",
        ]);
        assert_eq!(links("https http httpx https:// قهوة https://قهوة.example،"), ["https://قهوة.example،"]);
        assert!(links("nothing").is_empty());
    }

    #[test]
    fn links_that_say_another_address_are_noticed() {
        assert!(misleads("www.bank.example", "https://evil.example/bank.example"));
        assert!(misleads("https://bank.example/login", "http://bank.example.evil.example/"));
        assert!(!misleads("bank.example", "https://www.bank.example/x"));
        assert!(!misleads("bank.example", "https://click.bank.example/x"));
        assert!(!misleads("Sign in", "https://anything.example"));
        assert!(!misleads("v2.0 is out", "https://a.example"));
        assert!(!misleads("me@bank.example", "mailto:me@bank.example"));
        // In a sentence.
        assert!(misleads("Go to https://bank.example now", "https://evil.example"));
        assert!(misleads("Sign in (bank.com)", "https://evil.example"));
        assert!(!misleads("Go to https://bank.example now", "https://bank.example/now"));
        assert!(!misleads("Open report.pdf", "https://files.example"));
    }
}
