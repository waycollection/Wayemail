use super::*;

/// Every letter is half as wide as the text is tall, and bold ones more; every picture is 200 by
/// 100, except `gone`.
struct Even;

impl Measure for Even {
    fn width(&self, text: &str, font: &Font) -> f32 {
        let letter = font.size * if font.weight > 500 { 0.6 } else { 0.5 };
        text.chars().filter(|letter| *letter != '\u{200b}').count() as f32 * (letter + font.spacing)
    }
    fn heights(&self, font: &Font) -> (f32, f32) {
        (font.size * 0.8, font.size * 0.2)
    }
    fn picture(&self, address: &str) -> Option<(f32, f32)> {
        (address != "gone").then_some((200., 100.))
    }
}

fn font() -> Font {
    Font {
        families: "sans-serif".into(),
        size: 10.,
        weight: 400,
        italic: false,
        color: Color::rgb(0),
        background: Color::CLEAR,
        underline: false,
        strike: false,
        spacing: 0.,
    }
}

fn page(html: &str, width: f32) -> Page {
    Message::read(html).lay_out(width, false, &font(), &Even)
}

/// Every text and where it is: x, and the y of its baseline.
fn texts(page: &Page) -> Vec<(String, f32, f32)> {
    page.items
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text { text, baseline, .. } => Some((text.trim_end().to_owned(), item.x, item.y + baseline)),
            _ => None,
        })
        .collect()
}

/// Every colored box: x, y, width, height.
fn boxes(page: &Page) -> Vec<(f32, f32, f32, f32)> {
    let boxed = page.items.iter().filter(|item| matches!(item.shape, Shape::Box { .. }));
    boxed.map(|item| (item.x, item.y, item.width, item.height)).collect()
}

fn text(text: &str, x: f32, y: f32) -> (String, f32, f32) {
    (text.into(), x, y)
}

#[test]
fn text_wraps_between_words() {
    // Each letter is 5 wide, a line 15 tall with its baseline at 10.5.
    let page = page("aaa bbb\n   ccc<br>dd", 40.);
    assert_eq!(texts(&page), [text("aaa bbb", 0., 10.5), text("ccc", 0., 25.5), text("dd", 0., 40.5)]);
    assert_eq!(page.height, 45.);
}

#[test]
fn words_too_long_break() {
    let page = page("<div>aaaaaaaaaaaa</div>", 25.);
    assert_eq!(texts(&page).into_iter().map(|(text, ..)| text).collect::<Vec<_>>(), ["aaaaa", "aaaaa", "aa"]);
}

#[test]
fn spaces_between_elements_are_kept_once() {
    let page = page("<b>a</b> <i>b</i><span> </span> c", 500.);
    let texts: Vec<String> = page.items.iter().filter_map(|item| match &item.shape {
        Shape::Text { text, .. } => Some(text.clone()),
        _ => None,
    }).collect();
    assert_eq!(texts.concat(), "a b c");
}

#[test]
fn margins_join() {
    // Paragraphs of 10 above and below, inside boxes that let them through.
    let page = page("<div><p>a</p></div><p>b</p>", 100.);
    assert_eq!(texts(&page), [text("a", 0., 20.5), text("b", 0., 45.5)]);
    assert_eq!(page.height, 60.);
}

#[test]
fn boxes_are_centered_and_bounded() {
    let html = "<div style='max-width:60px;margin:0 auto;background:red;padding:5px'>a</div>\
                <div style='width:50%;background:red;margin-left:auto'>b</div>";
    assert_eq!(boxes(&page(html, 100.)), [(15., 0., 70., 25.), (50., 25., 50., 15.)]);
    // In a narrower room it's as wide as that.
    assert_eq!(boxes(&page(html, 40.))[0].2, 40.);
}

#[test]
fn tables_share_out_their_width() {
    let html = |width: &str| format!("<table width={width} cellspacing=0 cellpadding=0><tr><td bgcolor=red width=30>a<td bgcolor=red>bb<td bgcolor=red width=50%>c</table>");
    assert_eq!(boxes(&page(&html("100"), 300.)), [(0., 0., 30., 15.), (30., 0., 20., 15.), (50., 0., 50., 15.)]);
    // As wide as the window, and still so when that's narrow.
    assert_eq!(boxes(&page(&html("100%"), 200.))[2], (100., 0., 100., 15.));
}

#[test]
fn a_table_is_as_wide_as_what_is_in_it() {
    let page = page("<table cellspacing=2 cellpadding=1 bgcolor=red><tr><td>aaaa<td>b<tr><td colspan=2>cc</table>", 300.);
    // 20 + 5, two of padding each, and three gaps of 2.
    assert_eq!(boxes(&page)[0], (0., 0., 35., 40.));
    assert_eq!(texts(&page)[2], text("cc", 3., 32.5));
}

/// How nearly every newsletter is made.
#[test]
fn a_newsletter_in_the_middle() {
    let html = "<body style='margin:0'><table width='100%' bgcolor='#eeeeee' cellpadding=0 cellspacing=0><tr><td align=center>\
        <table width=600 bgcolor='#ffffff' cellpadding=0 cellspacing=0 style='max-width:600px'><tr><td style='padding:20px'>hello</td></tr></table>\
        </td></tr></table>";
    let wide = page(html, 1000.);
    assert_eq!(boxes(&wide), [(0., 0., 1000., 55.), (200., 0., 600., 55.)]);
    assert_eq!(texts(&wide), [text("hello", 220., 30.5)]);
}

#[test]
fn cells_align_what_is_in_them() {
    let html = "<table cellpadding=0 cellspacing=0><tr><td width=50 height=45 valign=top>a<td width=50 align=center>b<td valign=bottom align=right width=50>c</table>";
    assert_eq!(texts(&page(html, 300.)), [text("a", 0., 10.5), text("b", 72.5, 25.5), text("c", 145., 40.5)]);
}

#[test]
fn cells_span_rows() {
    let html = "<table cellpadding=0 cellspacing=0><tr><td rowspan=2 valign=top><div style='height:50px;background:red'>a</div><td>b<tr><td>c</table>";
    let page = page(html, 300.);
    assert_eq!(page.height, 50.);
    assert_eq!(texts(&page).iter().map(|(_, x, _)| *x).collect::<Vec<_>>(), [0., 5., 5.]);
}

#[test]
fn broken_tables_still_show() {
    for html in [
        "<table>text<tr>a<td>b</table>",
        "<table><td>a<table><td>b</table></table>",
        "<table><tr></tr></table>x",
        "<table><tr><td colspan=99999 rowspan=99999>a</table>",
        "<tr><td>a</td></tr>",
        "<div style='display:table-cell'>a</div>",
    ] {
        assert!(!texts(&page(html, 100.)).is_empty(), "{html}");
    }
}

#[test]
fn pictures_keep_their_shape() {
    let sizes = |html: &str, width: f32| -> Vec<(f32, f32)> {
        let page = page(html, width);
        page.items.iter().filter(|item| matches!(item.shape, Shape::Picture { .. })).map(|item| (item.width, item.height)).collect()
    };
    assert_eq!(sizes("<img src=a>", 500.), [(200., 100.)]);
    assert_eq!(sizes("<img src=a width=100>", 500.), [(100., 50.)]);
    assert_eq!(sizes("<img src=a style='max-width:100%'>", 50.), [(50., 25.)]);
    assert_eq!(sizes("<img src=a width=400 style='width:100%;max-width:400px;height:auto;display:block'>", 100.), [(100., 50.)]);
    // One that isn't here has the room it asked for, and one that's only a dot isn't even wanted.
    assert_eq!(sizes("<img src=gone width=30 height=20><img src=a width=1 height=1>", 500.), [(30., 20.)]);
    // Its attributes say how tall it'll be, before it's here.
    assert_eq!(sizes("<img src=gone width=300 height=150 style='width:100px;height:auto'>", 500.), [(100., 50.)]);
    // In a table it doesn't push past the window.
    assert_eq!(sizes("<table width='100%' cellpadding=0 cellspacing=0><tr><td><img src=a style='max-width:100%'></table>", 80.), [(80., 40.)]);
}

#[test]
fn dots_that_tell_of_reading_are_never_asked_for() {
    let message = Message::read("<img src=dot width=1 height=1><img src=hidden style='display:none'><img src=real width=50><div style='background:url(\"back.png\")'>a</div>");
    assert_eq!(message.pictures(500., &font(), &Even), ["real", "back.png"]);
}

/// Side by side where there's room for 480, one under the other where there isn't, without asking
/// how wide the window is: some newsletters do this.
#[test]
fn columns_that_stack_by_arithmetic() {
    let column = "<div style='display:inline-block;width:50%;min-width:10px;max-width:100%;width:calc(230400px - 48000%);min-width:calc(50%);background:red'>a</div>";
    let html = format!("<div style='font-size:0'>{column}{column}</div>");
    assert_eq!(boxes(&page(&html, 500.)).iter().map(|(x, _, width, _)| (*x, *width)).collect::<Vec<_>>(), [(0., 250.), (250., 250.)]);
    assert_eq!(boxes(&page(&html, 400.)).iter().map(|(x, _, width, _)| (*x, *width)).collect::<Vec<_>>(), [(0., 400.), (0., 400.)]);
}

#[test]
fn newspaper_columns() {
    let html = format!("<div style='columns:2;column-gap:10px'>{}</div>", "<div style='height:20px;background:red'>a</div>".repeat(4));
    assert_eq!(boxes(&page(&html, 110.)), [(0., 0., 50., 20.), (0., 20., 50., 20.), (60., 0., 50., 20.), (60., 20., 50., 20.)]);
}

#[test]
fn links_are_known_by_what_shows_them() {
    let page = page("<a href='https://a'>one <b>two</b><img src=x></a> <a href=' https://b '>b</a><a name=x>c</a>", 900.);
    assert_eq!(page.links, ["https://a", "https://b"]);
    let links: Vec<Option<u32>> = page.items.iter().map(|item| item.link).collect();
    assert_eq!(links, [Some(0), Some(0), Some(0), None, Some(1), None]);
}

#[test]
fn a_button_has_room_around_its_text() {
    let page = page("<div style='text-align:center'><a href=x style='background:#00f;color:#fff;padding:10px 20px;border-radius:4px;display:inline-block'>go</a></div>", 200.);
    assert_eq!(boxes(&page), [(75., 0., 50., 35.)]);
    assert_eq!(texts(&page), [text("go", 95., 20.5)]);
}

#[test]
fn styles_win_in_order() {
    let color = |html: &str| {
        let page = page(html, 500.);
        page.items.iter().find_map(|item| match &item.shape {
            Shape::Text { font, .. } => Some(font.color),
            _ => None,
        })
    };
    let (red, blue) = (Some(Color::rgb(0xff0000)), Some(Color::rgb(0x0000ff)));
    assert_eq!(color("<style>.a{color:red} p{color:blue}</style><p class=a>x"), red);
    assert_eq!(color("<style>p{color:red}p{color:blue}</style><p>x"), blue);
    assert_eq!(color("<style>p{color:red}</style><p style='color:blue'>x"), blue);
    assert_eq!(color("<style>p{color:red!important}</style><p style='color:blue'>x"), red);
    assert_eq!(color("<style>td p{color:red}</style><table><tr><td><div><p>x</table>"), red);
    assert_eq!(color("<style>td>p{color:red}</style><table><tr><td><div><p style='color:#00f'>x</table>"), blue);
    assert_eq!(color("<font color=red><span>x"), red);
}

#[test]
fn narrow_windows_have_their_own_rules() {
    let html = "<style>@media (max-width:600px){.m{display:block!important;width:100%!important}}</style>\
        <table width='100%' cellpadding=0 cellspacing=0><tr><td class=m width='50%'>a</td><td class=m width='50%'>b</td></tr></table>";
    assert_eq!(texts(&page(html, 800.)), [text("a", 0., 10.5), text("b", 400., 10.5)]);
    // One under the other.
    assert_eq!(texts(&page(html, 400.)), [text("a", 0., 10.5), text("b", 0., 25.5)]);
}

#[test]
fn what_is_hidden_takes_no_room() {
    let html = "<div style='display:none;max-height:0'>preview</div><div style='font-size:0;line-height:0'>gap</div>\
        <script>alert(1)</script><style>x</style><input value=a><iframe src=x>f</iframe>shown";
    let page = page(html, 500.);
    assert_eq!(texts(&page), [text("shown", 0., 10.5)]);
}

#[test]
fn what_is_clipped_away_is_gone() {
    let html = "<div style='width:0;height:0;overflow:hidden'>preview preview</div><div style='max-height:20px;overflow:hidden'>a<br>b<br>c</div>d";
    let page = page(html, 500.);
    let shown: Vec<String> = texts(&page).into_iter().map(|(text, ..)| text).collect();
    assert_eq!(shown, ["a", "b", "d"]);
    assert_eq!(page.height, 35.);
}

#[test]
fn lists_have_marks_beside_them() {
    let page = page("<ol start=9><li>a<li>b</ol><ul style='list-style:none;padding:0'><li>c</ul>", 500.);
    let texts: Vec<String> = texts(&page).into_iter().map(|(text, ..)| text).collect();
    assert_eq!(texts, ["a", "9.", "b", "10.", "c"]);
    assert!(page.items[1].x < 40. && page.items[0].x == 40.);
}

#[test]
fn arabic_goes_from_the_right() {
    let page = page("<p>مرحبا <b>يا</b> Lina</p>", 200.);
    let texts = texts(&page);
    let x = |part: &str| texts.iter().find(|(text, ..)| text.trim() == part).unwrap().1;
    assert!(x("مرحبا") > x("يا") && x("يا") > x("Lina"), "{texts:?}");
    let end = page.items.iter().map(|item| item.x + item.width).fold(0., f32::max);
    assert_eq!(end, 200.);
}

#[test]
fn columns_that_float_sit_side_by_side() {
    let column = |color: &str| format!("<table align=left width=100 cellpadding=0 cellspacing=0 bgcolor={color}><tr><td>a</table>");
    let html = format!("<div>{}{}</div><div style='clear:both'>under</div>", column("red"), column("blue"));
    assert_eq!(boxes(&page(&html, 250.)), [(0., 0., 100., 15.), (100., 0., 100., 15.)]);
    assert_eq!(boxes(&page(&html, 150.)), [(0., 0., 100., 15.), (0., 15., 100., 15.)]);
    assert_eq!(texts(&page(&html, 250.))[2], text("under", 0., 25.5));
}

/// Made to break things: it ends, soon, and shows what it can.
#[test]
fn hostile_pages_end() {
    let deep = |tag: &str| format!("{}x{}", format!("<{tag}>").repeat(5000), format!("</{tag}>").repeat(5000));
    let began = std::time::Instant::now();
    for html in [
        deep("div"),
        deep("table><tr><td"),
        deep("b"),
        deep("ul><li"),
        format!("<div style='{}'>x</div>", "width:calc(".repeat(3000)),
        "<img src=a width=99999999 height=99999999><div style='padding:1e38px;margin:-1e38px;font-size:1e9px'>x</div>".into(),
        "<table><tr>".to_owned() + &"<td>a".repeat(5000) + "</table>",
        "a".repeat(200_000),
        "\u{202e}\u{2066}مرحبا\0\u{fffc}<b>\u{200f}</b>".repeat(50),
    ] {
        let page = page(&html, 300.);
        assert!(page.items.iter().all(|item| (item.x + item.y + item.width + item.height).is_finite()));
    }
    assert!(began.elapsed() < std::time::Duration::from_secs(20), "{:?}", began.elapsed());
}

/// Each made to take one part of it down. In a time a person would wait.
#[test]
fn hostile_styles_end() {
    let styled = |css: &str, body: &str| format!("<style>{css}</style>{body}");
    let nested = |deep: usize| format!("{}<p>x</p>{}", "<div>".repeat(deep), "</div>".repeat(deep));
    let queries = |names: &str| format!("@media {} {{", vec![names; 300].join(","));
    let cases = [
        ("a letter in an address", "<p style=\"background:url(é\">x</p>".to_owned()),
        ("a letter after a condition", styled("a[b]é{} é[é]é{} .é#é:é{}", "x")),
        ("many ways to match", styled(".x div div div div div div div div p{color:red}", &nested(200))),
        ("many ways to match, mixed", styled(".x div > div div > div div ~ div div + div div p{color:red}", &nested(200))),
        ("conditions in conditions", styled(&(queries("(min-width:1px)").repeat(4) + "p{color:red}}}}}"), "<p>x</p>")),
        ("very deep", "<div>".repeat(300_000) + "x"),
        ("looks that multiply", (0..2000).map(|at| format!("<b a={at}>")).collect::<String>() + &"<p>x".repeat(20_000)),
        ("very many rules", styled(&"p.a b{color:red}".repeat(100_000), &"<p class=a><b>x</b></p>".repeat(3000))),
        ("a very long selector", styled(&("a>".repeat(200_000) + "a{color:red}"), "<a>x</a>")),
    ];
    for (what, html) in cases {
        let (done, ended) = std::sync::mpsc::channel();
        let began = std::time::Instant::now();
        std::thread::spawn(move || {
            page(&html, 300.);
            done.send(()).ok();
        });
        assert!(ended.recv_timeout(std::time::Duration::from_secs(12)).is_ok(), "{what}, after {:?}", began.elapsed());
    }
}

#[test]
fn quoting_keeps_looks_and_drops_what_runs() {
    let html = "<html><head><style>p{color:red}</style><script>x()</script></head><body onload=x()><p class=a onclick='x()'>1 &lt; 2 <a href=' JavaScript:x()'>b</a><br><img src=c alt='\"'></p></body></html>";
    assert_eq!(
        quotable(html),
        "<style>p{color:red}</style><p class=\"a\">1 &lt; 2 <a>b</a><br><img src=\"c\" alt=\"&quot;\"></p>"
    );
    // Read again it's the same.
    assert_eq!(quotable(&quotable(html)), quotable(html));
}

#[test]
fn a_page_grows_with_all_that_is_in_it() {
    let html = "<div style=\"border:2px solid red;border-radius:4px;padding:3px;letter-spacing:1px\">ab</div>";
    let small = page(html, 200.);
    let mut big = small.clone();
    big.scale(1.5);
    assert_eq!((big.width, big.height), (small.width * 1.5, small.height * 1.5));
    assert_eq!(big.items.len(), small.items.len());
    for (big, small) in big.items.iter().zip(&small.items) {
        assert_eq!((big.x, big.y, big.width, big.height), (small.x * 1.5, small.y * 1.5, small.width * 1.5, small.height * 1.5));
        match (&big.shape, &small.shape) {
            (Shape::Text { font: big, baseline: low, .. }, Shape::Text { font: small, baseline: high, .. }) => {
                assert_eq!((big.size, big.spacing, *low), (small.size * 1.5, small.spacing * 1.5, high * 1.5));
            }
            (Shape::Box { border: big, radius: round, .. }, Shape::Box { border: small, radius, .. }) => {
                assert_eq!((big[0].width, round[0]), (small[0].width * 1.5, radius[0] * 1.5));
            }
            _ => panic!("another shape"),
        }
    }
}
