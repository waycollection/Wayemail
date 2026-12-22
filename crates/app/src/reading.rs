//! The reading pane: the open thread as a conversation, as plain text for now.

use crate::{
    fonts, format, icons,
    settings::Layout,
    window::{HOVER, Mail, Opened, clear},
};
use waykit::{
    ActiveTheme as _, Context, FontWeight, IntoElement, MotionDurationExt as _, SharedString,
    components::{Button, ButtonSize, Spinner, hover_scrollbar},
    div, ease_in_out,
    prelude::*,
    px, rgb, svg,
};

/// How much of a text is shown before asking: laying out a whole log file takes long.
const LONG: usize = 40_000;

/// Behind initials: far enough apart, and white reads on all of them.
const COLORS: [u32; 7] = [0x7d_4b_c4, 0xa8_55_2a, 0x20_79_7a, 0x4a_5f_b0, 0xa0_3c_62, 0x3b_75_40, 0x7a_6a_25];

fn initials(name: &str) -> String {
    let words = name.split_whitespace().filter_map(|word| word.chars().find(|letter| letter.is_alphanumeric()));
    let letters: Vec<char> = words.collect();
    let shown = match letters.as_slice() {
        [first, .., last] => vec![*first, *last],
        [only] => vec![*only],
        [] => vec!['?'],
    };
    shown.into_iter().flat_map(char::to_uppercase).collect()
}

fn color(address: &str) -> u32 {
    let sum = address.bytes().fold(0_usize, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte.to_ascii_lowercase().into()));
    COLORS[sum % COLORS.len()]
}

/// The first `most` bytes or so of a text, ending between characters.
fn first(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

impl Mail {
    pub fn reading(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let secondary = cx.theme().secondary_label;
        if self.opened.is_empty() {
            let text = match self.selected.len() {
                0 if self.threads.is_empty() => String::new(),
                0 => "No conversation selected".into(),
                1 => String::new(),
                selected => format!("{selected} conversations selected"),
            };
            return div().size_full().flex().items_center().justify_center().text_color(secondary).child(text);
        }
        let subject = Some(self.opened[0].header.subject.trim()).filter(|subject| !subject.is_empty());
        let subject = SharedString::from(subject.unwrap_or("No subject").to_owned());
        let now = jiff::Zoned::now();
        let messages: Vec<_> = self
            .opened
            .iter()
            .enumerate()
            .map(|(at, opened)| self.message(at, opened, &now, cx).into_any_element())
            .collect();
        let slim = self.settings.layout == Layout::SlimSidebar;
        div()
            .relative()
            .size_full()
            .group("reading-bar")
            .child(
                div()
                    .id("reading")
                    .size_full()
                    .overflow_y_scroll()
                    .smooth_scroll()
                    .track_scroll(&self.reading_scroll)
                    .px(px(22.))
                    .py(px(18.))
                    .child(
                        div()
                            .w_full()
                            // Lines not too long to read, where there's room to spare.
                            .when(slim, |this| this.max_w(px(760.)).mx_auto())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .font_family(fonts::DISPLAY)
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_selectable(true)
                                    .child(subject),
                            )
                            .children(messages),
                    ),
            )
            .child(hover_scrollbar("reading-bar", &self.reading_scroll, cx))
    }

    fn message(&self, at: usize, opened: &Opened, now: &jiff::Zoned, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (secondary, hover, raised) = (theme.secondary_label, theme.control_hover, theme.raised);
        let header = &opened.header;
        let from = [&header.from_name, &header.from_address].into_iter().find(|name| !name.is_empty());
        let from = from.map_or("Unknown sender", String::as_str);
        let date = format::full_date(header.date, now);
        let avatar = |size: f32| {
            div()
                .flex_none()
                .size(px(size))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(color(&header.from_address)))
                .text_color(rgb(0xff_ff_ff))
                .text_size(px(size * 0.38))
                .font_weight(FontWeight::SEMIBOLD)
                .child(initials(from))
        };
        let card = div().rounded(px(12.)).rounded_smoothing(1.).bg(raised);
        let dated = div().flex_none().text_size(px(12.)).text_color(secondary).child(date);
        if !opened.unfolded {
            let snippet = opened.body.as_ref().map(|body| wayemail_sync::snippet(&body.text)).unwrap_or_default();
            return card
                .id(("message", header.msgid))
                .flex()
                .items_center()
                .gap_2p5()
                .px_3()
                .py(px(9.))
                .hover_style(move |style| style.bg(hover))
                .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                .on_click(cx.listener(move |this, _, _, cx| this.unfold(at, cx)))
                .child(avatar(24.))
                .child(div().flex_none().max_w(px(200.)).truncate().font_weight(FontWeight::MEDIUM).child(from.to_owned()))
                .child(div().flex_1().min_w_0().truncate().text_color(secondary).child(snippet))
                .child(dated);
        }
        let to = match header.to.trim() {
            "" => "to nobody named".to_owned(),
            to => format!("to {to}"),
        };
        let head = div()
            .id(("head", header.msgid))
            .flex()
            .items_center()
            .gap_2p5()
            .rounded(px(7.))
            .bg(clear(hover))
            // The only message has nothing to fold away for.
            .when(self.opened.len() > 1, |this| {
                this.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.unfold(at, cx)))
            })
            .child(avatar(30.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .items_baseline()
                            .child(div().flex_shrink(0.).max_w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(from.to_owned()))
                            // Who it really is from: a name can say anything.
                            .when(!header.from_name.is_empty(), |this| {
                                this.child(
                                    div().min_w_0().truncate().text_size(px(12.)).text_color(secondary).child(header.from_address.clone()),
                                )
                            }),
                    )
                    .child(div().truncate().text_size(px(12.)).text_color(secondary).child(to)),
            )
            .child(dated);
        let text = |text: SharedString| div().text_size(px(14.)).line_height(px(21.)).text_selectable(true).child(text);
        let quiet = |text: &'static str| div().text_color(secondary).child(text);
        let body = match &opened.body {
            None if opened.lacks_body => quiet("Gmail couldn't give this message's text"),
            None => div()
                .flex()
                .items_center()
                .gap_2()
                .child(Spinner::new(("body", header.msgid)).size(ButtonSize::Mini))
                .child(quiet("Getting this message")),
            Some(body) if body.text.is_empty() => quiet("This message has no text"),
            Some(body) if opened.whole || body.text.len() <= LONG => text(body.text.clone().into()),
            Some(body) => div()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .child(text(first(&body.text, LONG).to_owned().into()))
                .child(Button::new(("whole", header.msgid), "Show the whole message").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(opened) = this.opened.get_mut(at) {
                            opened.whole = true;
                            cx.notify();
                        }
                    },
                ))),
        };
        let attachments = opened.body.as_ref().map(|body| body.attachments.clone()).unwrap_or_default();
        card.id(("message", header.msgid)).flex().flex_col().gap_3().px_4().py(px(14.)).child(head).child(body).when(
            !attachments.is_empty(),
            |this| {
                this.child(div().flex().flex_wrap().gap_2().children(attachments.into_iter().map(|(name, size)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .max_w(px(280.))
                        .px_2p5()
                        .py_2()
                        .rounded(px(10.))
                        .rounded_smoothing(1.)
                        .bg(theme.control)
                        .child(svg().data(icons::CLIP).flex_none().size(px(18.)).text_color(theme.accent_hover))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().truncate().child(name))
                                .child(div().text_size(px(12.)).text_color(secondary).child(format::size(size))),
                        )
                })))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_of_all_kinds_of_names() {
        assert_eq!(initials("Lina Haddad"), "LH");
        assert_eq!(initials("Omar bin Saleh"), "OS");
        assert_eq!(initials("someone@example.com"), "S");
        assert_eq!(initials("\"(Shop)\""), "S");
        assert_eq!(initials("نور عزيز"), "نع");
        assert_eq!(initials("  "), "?");
    }

    #[test]
    fn long_texts_end_between_characters() {
        assert_eq!(first("قهوة", 3), "ق");
        assert_eq!(first("abc", 9), "abc");
    }
}
