//! Lays out many pages, given as files, and says only how that went: `survey FOLDER WIDTH`.

use std::time::Instant;
use wayemail_html::{Color, Font, Measure, Message};

struct About;

impl Measure for About {
    fn width(&self, text: &str, font: &Font) -> f32 {
        text.chars().map(|letter| if letter.is_ascii() { 0.52 } else { 0.7 }).sum::<f32>() * font.size
    }
    fn heights(&self, font: &Font) -> (f32, f32) {
        (font.size * 0.95, font.size * 0.24)
    }
    fn picture(&self, _: &str) -> Option<(f32, f32)> {
        None
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(folder), Some(width)) = (arguments.next(), arguments.next().and_then(|width| width.parse::<f32>().ok())) else {
        return eprintln!("survey FOLDER WIDTH");
    };
    let font = Font {
        families: "sans-serif".into(), size: 14., weight: 400, italic: false, color: Color::rgb(0), background: Color::CLEAR,
        underline: false, strike: false, spacing: 0.,
    };
    let (mut count, mut empty, mut plain, mut wide, mut items) = (0, 0, 0, Vec::new(), Vec::new());
    let mut times = Vec::new();
    for file in std::fs::read_dir(folder).expect("a folder").flatten() {
        let html = std::fs::read(file.path()).unwrap_or_default();
        let html = String::from_utf8_lossy(&html);
        let began = Instant::now();
        let page = Message::read(&html).lay_out(width, false, &font, &About);
        times.push((began.elapsed(), html.len(), file.file_name()));
        count += 1;
        empty += usize::from(page.items.is_empty());
        plain += usize::from(page.is_plain());
        if page.width > width + 1. {
            wide.push((page.width as u32, file.file_name()));
        }
        if std::env::var_os("WIDE").is_some_and(|name| name == file.file_name()) {
            for item in page.items.iter().filter(|item| item.x + item.width > width + 1.).take(5) {
                let kind = format!("{:?}", item.shape);
                println!("wide {} {} {} {} {}", item.x, item.y, item.width, item.height, &kind[..3]);
            }
        }
        if std::env::var_os("EACH").is_some() {
            println!("each {} {} {}", file.file_name().display(), page.width as u32, page.height as u32);
        }
        items.push(page.items.len());
    }
    times.sort();
    items.sort_unstable();
    wide.sort_by(|one, other| other.cmp(one));
    println!("{count} pages, {empty} empty, {plain} plain, {} wider than the window", wide.len());
    println!("widest: {:?}", &wide[..wide.len().min(12)]);
    println!("items: half {}, most {}", items[count / 2], items[count - 1]);
    println!("time: half {:?}, 99% {:?}, slowest {:?}", times[count / 2].0, times[count * 99 / 100].0, &times[count - 3..]);
}
