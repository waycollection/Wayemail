//! The reading pane: the open thread as a conversation, as plain text for now.

use crate::{
    attached::{Do, Dragged},
    composer::Answer,
    fonts, format,
    html_view::addresses,
    icons,
    motion::arrive,
    settings::Layout,
    tip::tip,
    window::{HOVER, Mail, Opened, clear},
};
use palette::IntoColor as _;
use waykit::{
    ActiveTheme as _, Context, CursorStyle, ExternalDragPayload, FileDragPaths, FontWeight, HighlightStyle, InteractiveText, IntoElement, MotionDurationExt as _, SharedString,
    DispatchPhase, ScrollWheelEvent, StyledText, UnderlineStyle, Window, canvas,
    components::{Button, ButtonSize, ButtonStyle, Spinner, hover_scrollbar},
    div, ease_in_out,
    prelude::*,
    px, rgb, svg,
};

/// How much of a text is shown before asking: laying out a whole log file takes long.
const LONG: usize = 40_000;

/// How far the wheel turns for one step of zoom: a touchpad says it in many small ones.
const NOTCH: f32 = 30.;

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
    pub fn reading(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
        let messages: Vec<_> = (0..self.opened.len())
            .map(|at| {
                let opened = self.opened[at].clone();
                self.message(at, &opened, &now, window, cx).into_any_element()
            })
            .collect();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let open = self.open_key().unwrap_or_default();
        div()
            .relative()
            .size_full()
            .group("reading-bar")
            .child(self.zoom_wheel(cx))
            .child(
                div()
                    .id("reading")
                    .size_full()
                    .overflow_y_scroll()
                    .smooth_scroll()
                    .track_scroll(&self.reading_scroll)
                    .px(px(22.))
                    .py(px(18.))
                    .child(arrive(
                        div()
                            .w_full()
                            // Lines not too long to read, where there's room to spare.
                            .when(slim, |this| this.max_w(px(760.)).mx_auto())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(fonts::DISPLAY)
                                            .text_size(px(20.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_selectable(true)
                                            .child(subject),
                                    )
                                    .child(self.message_zoom("reading", cx)),
                            )
                            .children(messages),
                        SharedString::from(format!("open-{}-{}", open.0, open.1)),
                        10.,
                    )),
            )
            .child(hover_scrollbar("reading-bar", &self.reading_scroll, cx))
    }

    fn message(&mut self, at: usize, opened: &Opened, now: &jiff::Zoned, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            let snippet = opened.body.as_ref().map(|body| wayemail_sync::snippet(&body.readable.text)).unwrap_or_default();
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
        let quiet = |text: &'static str| div().text_color(secondary).child(text);
        let as_text = opened.as_text.unwrap_or(self.settings.plain);
        let laid = if as_text { None } else { self.lay_out(opened, window, cx) };
        let mut blocked = false;
        let body = match &opened.body {
            None if opened.lacks_body => quiet("Gmail couldn't give this message's text").px_4(),
            None => div()
                .px_4()
                .flex()
                .items_center()
                .gap_2()
                .child(Spinner::new(("body", header.msgid)).size(ButtonSize::Mini))
                .child(quiet("Getting this message")),
            Some(_) if let Some((page, plain, waits)) = laid => {
                blocked = waits;
                let dark = cx.theme().is_dark;
                let ours = plain || dark && self.settings.darken;
                let wide = page.width > self.message_width() + 1.;
                let page = self.page(&page, opened, ours, cx);
                // As it was made: on a light page, unless it's made for dark ones or says nothing.
                let light = !ours && !(dark && opened.body.as_ref().is_some_and(|body| body.message.as_ref().is_some_and(|message| message.knows_dark())));
                let page = div()
                    .id(("page", header.msgid))
                    .w_full()
                    .when(wide, |this| this.overflow_x_scroll())
                    .when(light, |this| this.bg(rgb(0xff_ff_ff)).rounded(px(8.)).rounded_smoothing(1.).overflow_hidden())
                    .child(page);
                div().child(page)
            }
            Some(body) if body.readable.text.is_empty() => quiet("This message has no text").px_4(),
            Some(body) => {
                let shown = &body.readable.text;
                let whole = opened.whole || shown.len() <= LONG;
                let part = if whole { shown.as_str() } else { first(shown, LONG) };
                div()
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .child(self.plain_text(header.msgid, part, cx))
                    .when(!whole, |this| {
                        this.child(Button::new(("whole", header.msgid), "Show the whole message").on_click(cx.listener(
                            move |this, _, _, cx| {
                                if let Some(opened) = this.opened.get_mut(at) {
                                    opened.whole = true;
                                    cx.notify();
                                }
                            },
                        )))
                    })
            }
        };
        let sender = header.from_address.clone();
        let banner = blocked.then(|| {
            div()
                .mx_4()
                .px_3()
                .py_1p5()
                .rounded(px(9.))
                .rounded_smoothing(1.)
                .bg(theme.control)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(160.)).child("Pictures from the internet aren't shown"))
                .child(Button::new(("pictures-once", header.msgid), "Show").on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(opened) = this.opened.get_mut(at) {
                        opened.pictures = true;
                        cx.notify();
                    }
                })))
                .child(Button::new(("pictures-always", header.msgid), "Always from this sender").on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.settings.picture_senders.push(sender.clone());
                        this.save_settings(cx);
                        cx.notify();
                    },
                )))
        });
        let draft = header.labels.iter().any(|label| label == "\\Draft");
        let several = header.recipients.len() > 1;
        let act = |id: &'static str, icon: &'static [u8], text: &'static str, key: Option<&'static str>, how: Answer, cx: &mut Context<Self>| {
            tip(div().id((id, header.msgid)), text, key)
                .child(Button::new((id, header.msgid + 1), text).icon(icon).on_click(cx.listener(move |this, _, _, cx| this.answer(at, how, cx))))
        };
        let answers = if draft {
            div().px_4().flex().child(
                Button::new(("edit-draft", header.msgid), "Edit draft")
                    .icon(icons::COMPOSE)
                    .style(ButtonStyle::Prominent)
                    .on_click(cx.listener(move |this, _, _, cx| this.edit_draft(at, cx))),
            )
        } else {
            div()
                .px_4()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(act("reply", icons::REPLY, "Reply", Some("R"), Answer::Sender, cx))
                .when(several, |this| this.child(act("reply-all", icons::REPLY_ALL, "Reply all", Some("A"), Answer::All, cx)))
                .child(act("forward", icons::FORWARD, "Forward", Some("F"), Answer::Forward, cx))
        };
        // As text, or as it was made; and out of what it's one of many of.
        let formatted = opened.body.as_ref().is_some_and(|body| body.message.is_some());
        let unsubscribe = header.unsubscribe.clone();
        let more = div()
            .px_4()
            .flex()
            .flex_wrap()
            .gap_2()
            .when(formatted, |this| {
                this.child(Button::new(("as-text", header.msgid), if as_text { "Show as it was made" } else { "Show as text" }).size(ButtonSize::Small).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(opened) = this.opened.get_mut(at) {
                            opened.as_text = Some(!as_text);
                            cx.notify();
                        }
                    }),
                ))
            })
            .when(!unsubscribe.is_empty(), |this| {
                this.child(Button::new(("unsubscribe", header.msgid), "Unsubscribe").size(ButtonSize::Small).on_click(cx.listener(
                    move |this, _, _, cx| this.unsubscribe(&unsubscribe, cx),
                )))
            });
        let account = self.open_key().map_or(0, |key| key.0);
        let attachments = opened.body.as_ref().map(|body| body.readable.attachments.clone()).unwrap_or_default();
        let body = match opened.body {
            // It just came, or was unfolded.
            Some(_) => arrive(body, ("body", header.msgid), 0.).into_any_element(),
            None => body.into_any_element(),
        };
        card.id(("message", header.msgid)).flex().flex_col().gap_3().py(px(14.)).child(head.mx_4()).children(banner).child(body).when(
            !attachments.is_empty(),
            |this| {
                this.child(div().px_4().flex().flex_wrap().gap_2().children(attachments.into_iter().enumerate().map(|(which, (name, size))| {
                    let msgid = header.msgid;
                    tip(div().id(SharedString::from(format!("attached-{msgid}-{which}"))), "Open", None)
                        .cursor_pointer()
                        .hover_style(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.attachment_do(account, msgid, which, Do::Open, cx)))
                        // Out to other apps, as a file: made only once it's dragged.
                        .on_drag(
                            Dragged { name: name.clone().into(), mail: cx.entity().downgrade(), of: (account, msgid, which) },
                            |dragged, at, _, cx| Dragged::chip(dragged.name.clone(), at, cx),
                        )
                        .external_drag_payload(|dragged: &Dragged, _, cx| {
                            let path = dragged.file(cx)?;
                            Some(ExternalDragPayload::Files(FileDragPaths::new([(path, false)])))
                        })
                        .flex()
                        .items_center()
                        .gap_2()
                        .max_w(px(280.))
                        .px_2p5()
                        .py_2()
                        .rounded(px(10.))
                        .rounded_smoothing(1.)
                        .bg(theme.control)
                        .child(svg().data(icons::CLIP).flex_none().size(px(18.)).text_color(theme.readable(theme.accent_hover)))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().truncate().child(name))
                                .child(div().text_size(px(12.)).text_color(secondary).child(format::size(size))),
                        )
                        .child(
                            tip(div().id(SharedString::from(format!("save-{msgid}-{which}"))), "Save", None).flex_none().child(
                                Button::icon_only(SharedString::from(format!("save-button-{msgid}-{which}")), icons::SAVE, "Save")
                                    .style(ButtonStyle::Plain)
                                    .size(ButtonSize::Small)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.attachment_do(account, msgid, which, Do::Save, cx);
                                    })),
                            ),
                        )
                })))
            },
        )
        .child(answers)
        .when(formatted || !header.unsubscribe.is_empty(), |this| this.child(more))
    }
}

impl Mail {
    /// Asks a sender for no more: on their page, or by a message that's only to be sent.
    fn unsubscribe(&mut self, written: &str, cx: &mut Context<Self>) {
        let addresses: Vec<&str> = written.split(',').map(|part| part.trim().trim_matches(['<', '>'])).collect();
        if let Some(page) = addresses.iter().find(|address| address.starts_with("https://") || address.starts_with("http://")) {
            return cx.open_url(page);
        }
        if let Some((to, subject, text)) = addresses.iter().find_map(|address| crate::composer::mailto(address)) {
            let subject = if subject.is_empty() { "Unsubscribe".into() } else { subject };
            self.write_with(to, subject, text, cx);
        }
    }

    /// A message that's only text, the addresses in it as links.
    fn plain_text(&self, msgid: u64, text: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let accent: waykit::Hsla = theme.readable(theme.accent_hover).into_color();
        let links = addresses(text);
        let style = HighlightStyle {
            color: Some(accent),
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(accent), ..Default::default() }),
            ..Default::default()
        };
        let any = !links.is_empty();
        let goes: Vec<String> = links.iter().map(|range| text[range.clone()].to_owned()).collect();
        let shown = StyledText::new(text.to_owned()).with_highlights(links.iter().cloned().map(|range| (range, style)));
        let this = cx.entity().downgrade();
        let zoom = self.settings.message_zoom;
        let (laid, over) = (shown.layout().clone(), links.clone());
        // Over the text, which can be selected and says so with a pointer of its own.
        let pointer = div().absolute().inset_0().cursor_with(move |at, _| {
            let letter = laid.index_for_position(at).ok()?;
            over.iter().any(|link| link.contains(&letter)).then_some(CursorStyle::PointingHand)
        });
        div().relative().max_w_full().text_size(px(14. * zoom)).line_height(px(21. * zoom)).text_selectable(true).child(
            InteractiveText::new(("text", msgid), shown).on_click(links, move |at, _, cx| {
                if let Some(address) = goes.get(at) {
                    this.update(cx, |this, cx| this.follow(address, "", cx)).ok();
                }
            }),
        )
        .when(any, |this| this.child(pointer))
    }

    /// How big messages are, and nothing else: smaller, back to their own size, bigger.
    pub fn message_zoom(&self, place: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, sign: &'static str, text: &'static str, key: &'static str, by: i32, cx: &mut Context<Self>| {
            tip(div().id((id, 0_usize)), text, Some(key)).child(
                Button::new((id, 1_usize), sign).style(ButtonStyle::Plain).size(ButtonSize::Small).on_click(cx.listener(move |this, _, _, cx| this.zoom_messages(by, cx))),
            )
        };
        let now = SharedString::from(format!("{:.0}%", self.settings.message_zoom * 100.));
        let (hover, secondary) = (cx.theme().label, cx.theme().secondary_label);
        div()
            .id(place)
            .flex_none()
            .flex()
            .items_center()
            .child(button("message-smaller", "−", "Smaller message", "Ctrl Alt −", -1, cx))
            .child(
                tip(div().id("message-size"), "Message zoom. Click for its own size", Some("Ctrl Alt 0"))
                    .w(px(42.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(secondary)
                    .cursor_pointer()
                    .hover_style(move |style| style.text_color(hover))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_messages(0, cx)))
                    .child(now),
            )
            .child(button("message-bigger", "+", "Bigger message", "Ctrl Alt +", 1, cx))
    }

    /// Ctrl and the wheel over a message change how big it is, before the wheel scrolls it.
    fn zoom_wheel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !event.modifiers.control || !bounds.contains(&event.position) {
                        return;
                    }
                    cx.stop_propagation();
                    let by = f32::from(event.delta.pixel_delta(px(20.)).y);
                    this.update(cx, |this, cx| {
                        this.wheel += by.clamp(-NOTCH, NOTCH);
                        if this.wheel.abs() >= NOTCH {
                            let up = this.wheel > 0.;
                            this.wheel = 0.;
                            this.zoom_messages(if up { 1 } else { -1 }, cx);
                        }
                    })
                    .ok();
                });
            },
        )
        .absolute()
        .inset_0()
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
