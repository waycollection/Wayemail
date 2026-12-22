//! The list of threads: tall rows, or one line each under columns.

use crate::{
    format, icons,
    settings::Layout,
    sidebar::name,
    window::{HOVER, Health, Mail, clear},
};
use std::ops::Range;
use wayemail_store::{Column, ThreadRow};
use waykit::{
    ActiveTheme as _, Context, FontWeight, IntoElement, MotionDurationExt as _, MouseButton, MouseDownEvent,
    SharedString, div, ease_in_out, prelude::*, px, rgb, scrollbar, svg, uniform_list,
};

/// Apple's yellow, for the dark appearance.
const YELLOW: u32 = 0xff_d6_0a;

/// A one-line row, as Wayplorer's Details.
const ROW: f32 = 26.;
const TALL_ROW: f32 = 74.;
const FROM: f32 = 170.;
const DATE: f32 = 96.;

fn or<'a>(text: &'a str, otherwise: &'a str) -> SharedString {
    if text.trim().is_empty() { otherwise } else { text }.to_owned().into()
}

impl Mail {
    pub fn list(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary_label;
        let columns = self.settings.layout == Layout::ReadingBelow;
        let unread = self.unread.get(&self.view).copied().unwrap_or(0);
        let top = if columns {
            self.columns(cx).into_any_element()
        } else {
            div()
                .flex()
                .flex_none()
                .items_baseline()
                .gap_2()
                .px_4()
                .pt_2()
                .pb_1p5()
                .child(div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(name(&self.view)))
                .when(unread > 0, |this| {
                    this.child(div().flex_none().text_size(px(12.)).text_color(secondary).child(format!("{unread} unread")))
                })
                .into_any_element()
        };
        let empty = self.threads.is_empty().then(|| {
            let text = match (&self.health, self.listed) {
                (_, false) => "",
                (Health::First { .. }, _) => "Your mail is on its way",
                _ => "Nothing here",
            };
            div().absolute().inset_0().flex().items_center().justify_center().text_color(secondary).child(text)
        });
        let handle = self.list_scroll.0.borrow().base_handle.clone();
        let (thumb, thumb_active) = (theme.scroll_thumb, theme.scroll_thumb_active);
        div().size_full().flex().flex_col().child(top).child(
            div()
                .relative()
                .group("list-bar")
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "threads",
                        self.threads.len(),
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            let now = jiff::Zoned::now();
                            range
                                .filter_map(|at| {
                                    let row = this.row(*this.threads.get(at)?)?;
                                    Some(this.thread_row(&row, columns, &now, cx).into_any_element())
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.list_scroll)
                    .smooth_scroll()
                    .size_full()
                    .px_1p5()
                    .pb_1p5(),
                )
                .children(empty)
                .child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .bottom(px(4.))
                        .right(px(2.))
                        .opacity(0.)
                        .group_hover_style("list-bar", |style| style.opacity(1.))
                        .child(scrollbar("threads-bar", &handle).colors(thumb, thumb_active).hover_through()),
                ),
        )
    }

    fn columns(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let label = theme.label;
        let title = |id: &'static str, text: &'static str, by: Column, cx: &mut Context<Self>| {
            let arrow = match self.sort {
                sort if sort.by != by => "",
                sort if sort.descending => " ↓",
                _ => " ↑",
            };
            div()
                .id(id)
                .truncate()
                .cursor_pointer()
                .hover_style(move |style| style.text_color(label))
                .child(format!("{text}{arrow}"))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(by, cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(ROW))
            .px_4()
            .text_size(px(12.))
            .text_color(theme.secondary_label)
            .border_b_1()
            .border_color(theme.separator)
            .child(div().flex_none().w(px(14.)))
            .child(title("by-from", "From", Column::From, cx).flex_none().w(px(FROM)))
            .child(title("by-subject", "Subject", Column::Subject, cx).flex_1().min_w_0())
            .child(title("by-date", "Date", Column::Date, cx).flex_none().w(px(DATE)).text_right())
    }

    fn thread_row(
        &self,
        row: &ThreadRow,
        columns: bool,
        now: &jiff::Zoned,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let thrid = row.thrid;
        let selected = self.selected == Some(thrid);
        let (accent, hover) = (theme.accent, theme.control_hover);
        let secondary = if selected { theme.on_accent } else { theme.secondary_label };
        let weight = if row.unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
        let from = or(&row.senders, "Unknown sender");
        let from = if row.count > 1 { format!("{from} ({})", row.count).into() } else { from };
        let subject = or(&row.subject, "No subject");
        let date = format::date(row.date, now);
        let clip = row
            .has_attachment
            .then(|| svg().data(icons::CLIP).flex_none().size(px(13.)).text_color(secondary));
        let star = |size: f32, always: bool| {
            let color = if row.starred { rgb(YELLOW) } else { theme.tertiary_label };
            (row.starred || always).then(|| {
                div()
                    .id(("star", thrid))
                    .flex_none()
                    .cursor_pointer()
                    .child(svg().data(icons::STAR).size(px(size)).text_color(if selected && !row.starred { secondary } else { color }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_star(thrid, cx);
                    }))
            })
        };
        let line = div()
            .id(("thread", thrid))
            .w_full()
            .overflow_hidden()
            .rounded(px(if columns { 6. } else { 9. }))
            .rounded_smoothing(1.)
            .when(selected, |this| this.bg(accent).text_color(theme.on_accent))
            .when(!selected, |this| {
                this.bg(clear(hover))
                    .hover_style(move |style| style.bg(hover))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.open(thrid, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_menu(event.position, thrid, cx);
                }),
            );
        if columns {
            line.h(px(ROW))
                .line_height(px(22.))
                .flex()
                .items_center()
                .gap_2()
                .px_2p5()
                .children(star(14., true))
                .child(div().flex_none().w(px(FROM)).truncate().font_weight(weight).child(from))
                .child(div().flex_1().min_w_0().truncate().font_weight(weight).child(subject))
                .children(clip)
                .child(div().flex_none().w(px(DATE)).text_right().text_size(px(12.)).text_color(secondary).child(date))
        } else {
            line.h(px(TALL_ROW))
                .flex()
                .flex_col()
                .justify_center()
                .px_2p5()
                // The same for every script: Arabic's own lines are taller.
                .line_height(px(22.))
                .child(
                    div()
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().flex_1().min_w_0().truncate().font_weight(weight).child(from))
                        .children(star(13., false))
                        .children(clip)
                        .child(div().flex_none().text_size(px(12.)).text_color(secondary).child(date)),
                )
                .child(div().h(px(22.)).truncate().font_weight(weight).child(subject))
                .child(div().h(px(22.)).truncate().text_size(px(12.)).text_color(secondary).child(SharedString::from(row.snippet.clone())))
        }
    }
}
