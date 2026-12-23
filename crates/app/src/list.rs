//! The list of threads: tall rows, or one line each under columns.

use crate::{
    settings::Filter,
    format,
    held::{Health, settings_of},
    icons,
    motion::arrive,
    settings::Layout,
    tip::tip,
    window::{HOVER, PICKED, Key, Mail, Panel, clear},
};
use std::ops::Range;
use wayemail_store::{Column, ThreadRow};
use waykit::{
    ActiveTheme as _, AnyElement, ClickEvent, Context, FontWeight, IntoElement, MotionDurationExt as _, MouseButton, MouseDownEvent,
    SharedString,
    components::{Button, ButtonSize, ButtonStyle, SegmentedControl},
    div, ease_in_out, prelude::*, px, rgb, scrollbar, svg, uniform_list,
};

/// Apple's yellow, for the dark appearance.
const YELLOW: u32 = 0xff_d6_0a;
/// And its orange.
const ORANGE: u32 = 0xff_9f_0a;

/// A one-line row, as Wayplorer's Details.
const ROW: f32 = 26.;
const TALL_ROW: f32 = 76.;
/// Between two of them.
const GAP: f32 = 5.;
const FROM: f32 = 170.;
const DATE: f32 = 96.;

/// How long mail that isn't read yet is called new, in seconds.
const NEW_FOR: i64 = 24 * 60 * 60;

fn is_new(unread: u32, date: i64, now: i64) -> bool {
    unread > 0 && now - date < NEW_FOR
}

fn or<'a>(text: &'a str, otherwise: &'a str) -> SharedString {
    if text.trim().is_empty() { otherwise } else { text }.to_owned().into()
}

impl Mail {
    pub fn list(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary_label;
        let columns = self.settings.layout == Layout::ReadingBelow;
        let unread: u32 =
            self.shown_accounts().into_iter().filter_map(|at| self.held[at].unread.get(&self.view)).sum();
        let selected = self.selected.len();
        let count = match selected {
            0 | 1 if unread > 0 => format!("{unread} unread"),
            0 | 1 => String::new(),
            selected => format!("{selected} selected"),
        };
        let more = tip(div().id("list-more-tip"), "Select all, mark all as read", Some("Ctrl A"))
            .relative()
            .flex_none()
            .child(
                Button::icon_only("list-more", icons::MORE, "More")
                    .style(ButtonStyle::Plain)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::List, cx))),
            )
            .when(self.panel == Some(Panel::List), |this| this.child(self.list_menu(cx)));
        let top = if columns {
            self.columns(more.into_any_element(), cx).into_any_element()
        } else {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(36.))
                .pl_4()
                .pr_2()
                .child(div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(self.title()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(secondary).child(count))
                .child(more)
                .into_any_element()
        };
        let first = self.shown_accounts().into_iter().any(|at| matches!(self.held[at].health, Health::First { .. }));
        let empty = self.threads.is_empty().then(|| {
            let text = match (first, self.listed) {
                (_, false) => "",
                (true, _) => "Your mail is on its way",
                _ => "Nothing here",
            };
            div().absolute().inset_0().flex().items_center().justify_center().text_color(secondary).child(text)
        });
        let handle = self.list_scroll.0.borrow().base_handle.clone();
        let (thumb, thumb_active) = (theme.scroll_thumb, theme.scroll_thumb_active);
        // What's listed of the inbox: everything, or without what's sent to many at once.
        let filters = (self.view == wayemail_store::View::Inbox && self.search.is_none()).then(|| {
            let this = cx.entity().downgrade();
            let all = Filter::ALL;
            let picked = all.iter().position(|filter| *filter == self.settings.filter).unwrap_or(0);
            let room = if columns { 420. } else { self.list_width() - 22. };
            div().flex_none().px(px(10.)).pb_2().when(columns, |this| this.pt_1p5()).child(
                SegmentedControl::new("filter", all.iter().map(|filter| filter.name()), picked)
                    .size(ButtonSize::Small)
                    .segment_width(room.min(460.) / all.len() as f32)
                    .label("Show")
                    .on_pick(move |at, _, cx| {
                        this.update(cx, |this, cx| this.set_filter(all[at], cx)).ok();
                    }),
            )
        });
        // Text of mail older than what's kept is only at Gmail.
        let more_there = self.search.as_ref().map(|search| {
            let waits = search.asked && search.gmail.len() < self.shown_accounts().len();
            let text = match (search.asked, waits) {
                (false, _) => "Search all of Gmail",
                (true, true) => "Gmail is looking",
                _ => "That's all Gmail found",
            };
            div().flex_none().px_4().pb_2().flex().child(
                Button::new("search-gmail", text).size(ButtonSize::Small).disabled(search.asked).on_click(cx.listener(|this, _, _, cx| this.search_gmail(cx))),
            )
        });
        div().size_full().flex().flex_col().child(top).children(filters).children(more_there).child(
            div()
                .relative()
                .group("list-bar")
                .flex_1()
                .min_h_0()
                .child(arrive(
                    div().size_full().child(uniform_list(
                        "threads",
                        self.threads.len(),
                        cx.processor(move |this, range: Range<usize>, window, cx| {
                            // To see that only the rows in view are drawn.
                            #[cfg(debug_assertions)]
                            if std::env::var_os("WAYEMAIL_COUNT").is_some() {
                                eprintln!("rows {range:?} of {}", this.threads.len());
                            }
                            let now = jiff::Zoned::now();
                            this.shift = this.shift.filter(|shift| !shift.is_over() && !cx.reduce_motion());
                            let shift = this.shift;
                            if shift.is_some() {
                                window.request_animation_frame();
                            }
                            let tall = if columns { ROW } else { TALL_ROW + GAP };
                            range
                                .filter_map(|at| {
                                    let key = *this.threads.get(at)?;
                                    let row = this.row(key)?;
                                    let row = this.thread_row(key, &row, columns, &now, cx);
                                    Some(match shift.map(|shift| shift.of(at)) {
                                        Some((away, shown)) => row.relative().top(px(away * tall)).opacity(shown).into_any_element(),
                                        None => row.into_any_element(),
                                    })
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.list_scroll)
                    .smooth_scroll()
                    .size_full()
                    .px_1p5()
                    .pb_1p5()),
                    ("place", self.place),
                    10.,
                ))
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

    fn columns(&self, more: AnyElement, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .pl_4()
            .pr_1()
            .text_size(px(12.))
            .text_color(theme.secondary_label)
            .border_b_1()
            .border_color(theme.separator)
            // Over the accounts' colors and the stars.
            .when(self.scope == crate::window::Scope::Every && self.held.len() > 1, |this| this.child(div().flex_none().w(px(7.))))
            .child(div().flex_none().w(px(14.)))
            .child(title("by-from", "From", Column::From, cx).flex_none().w(px(FROM)))
            .child(title("by-subject", "Subject", Column::Subject, cx).flex_1().min_w_0())
            .child(title("by-date", "Date", Column::Date, cx).flex_none().w(px(DATE)).text_right())
            .child(more)
    }

    fn thread_row(
        &self,
        key: Key,
        row: &ThreadRow,
        columns: bool,
        now: &jiff::Zoned,
        cx: &mut Context<Self>,
    ) -> waykit::Div {
        let theme = cx.theme();
        let selected = self.selected.contains(&key);
        let id = SharedString::from(format!("{}-{}", key.0, key.1));
        // Whose it is, where several accounts' mail is together.
        let whose = (self.scope == crate::window::Scope::Every && self.held.len() > 1).then(|| {
            let account = settings_of(&self.settings.accounts, &self.held[key.0].address);
            div()
                .flex_none()
                .size(px(7.))
                .rounded_full()
                .bg(rgb(account.map_or(0, |account| account.rgb())))
                .when(selected, |this| this.border_1().border_color(theme.on_accent))
        });
        let (accent, hover) = (theme.accent, theme.control_hover);
        let secondary = if selected { theme.on_accent } else { theme.secondary_label };
        let weight = if row.unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
        let from = or(&row.senders, "Unknown sender");
        let from = if row.count > 1 { format!("{from} ({})", row.count).into() } else { from };
        let subject = or(&row.subject, "No subject");
        // What matters is shown as it was sent. Of the rest, what it comes to, over its subject.
        let top = self.top.contains(&key);
        let matters = top || row.priority >= wayemail_sync::IMPORTANT;
        let (title, about) = match (row.summary.as_str(), matters) {
            ("", _) => (subject.clone(), SharedString::from(row.snippet.clone())),
            (summary, true) => (subject.clone(), summary.to_owned().into()),
            (summary, false) => (SharedString::from(summary.to_owned()), subject.clone()),
        };
        let mark = matters.then(|| {
            let why = if row.reason.is_empty() { "It looks important".to_owned() } else { format!("Important: {}", row.reason) };
            tip(div().id(SharedString::from(format!("top-{id}"))), why, None)
                .flex_none()
                .child(svg().data(icons::IMPORTANT).size(px(14.)).text_color(if selected { theme.on_accent } else { theme.readable(rgb(ORANGE)) }))
        });
        let new = is_new(row.unread, row.date, now.timestamp().as_second()).then(|| {
            // The other way around on a selected row, which is of the same color.
            let (behind, letters) = if selected { (theme.on_accent, accent) } else { (accent, theme.on_accent) };
            div()
                .flex_none()
                .px(px(5.))
                .rounded(px(4.))
                .bg(behind)
                .text_color(letters)
                .text_size(px(10.))
                .line_height(px(15.))
                .font_weight(FontWeight::BOLD)
                .child("NEW")
        });
        let due = row.deadline.filter(|due| *due > wayemail_sync::now()).map(|due| format!("By {}", format::date(due, now)));
        let date = format::date(row.date, now);
        let clip = row
            .has_attachment
            .then(|| svg().data(icons::CLIP).flex_none().size(px(13.)).text_color(secondary));
        let star = |size: f32, always: bool| {
            let color = if row.starred { theme.readable(rgb(YELLOW)) } else { theme.tertiary_label };
            (row.starred || always).then(|| {
                tip(div().id(SharedString::from(format!("star-{id}"))), if row.starred { "Remove star" } else { "Star" }, None)
                    .flex_none()
                    .cursor_pointer()
                    .child(svg().data(icons::STAR).size(px(size)).text_color(if selected && !row.starred { secondary } else { color }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_star(key, cx);
                    }))
            })
        };
        let raised = theme.raised;
        let line = div()
            .id(SharedString::from(format!("thread-{id}")))
            .w_full()
            .overflow_hidden()
            .rounded(px(if columns { 6. } else { 9. }))
            .rounded_smoothing(1.)
            // Cards of their own, with a gap between them.
            .bg(match selected {
                true => accent,
                false if columns => clear(hover),
                false => raised,
            })
            .when(selected, |this| this.text_color(theme.on_accent))
            .when(!selected, |this| this.hover_style(move |style| style.bg(hover)))
            .transitions(move |transitions| transitions.bg(if selected { PICKED } else { HOVER }.with_easing(ease_in_out)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                let keys = event.modifiers();
                this.clicked(key, keys.control, keys.shift, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    // Of what's selected, if this is among it.
                    if !this.selected.contains(&key) {
                        this.open(key, cx);
                    }
                    this.panel = Some(Panel::Menu(event.position));
                    cx.notify();
                }),
            );
        let line = if columns {
            line.h(px(ROW))
                .line_height(px(22.))
                .flex()
                .items_center()
                .gap_2()
                .px_2p5()
                .children(whose)
                .children(star(14., true))
                .child(div().flex_none().w(px(FROM)).truncate().font_weight(weight).child(from))
                .children(mark)
                .children(new)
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
                        .children(whose)
                        .children(mark)
                        .child(div().flex_1().min_w_0().truncate().font_weight(weight).child(from))
                        .children(due.map(|due| div().flex_none().text_size(px(11.)).text_color(if selected { theme.on_accent } else { theme.readable(rgb(ORANGE)) }).child(due)))
                        .children(star(13., false))
                        .children(clip)
                        .child(div().flex_none().text_size(px(12.)).text_color(secondary).child(date)),
                )
                .child(
                    div()
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .children(new)
                        .child(div().flex_1().min_w_0().truncate().font_weight(weight).child(title)),
                )
                .child(div().h(px(22.)).truncate().text_size(px(12.)).text_color(secondary).child(about))
        };
        // The gap is the row's own, as all rows are as tall as one another.
        div().when(!columns, |this| this.pb(px(GAP))).child(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_is_new_for_a_day_or_until_its_read() {
        let now = 1_000_000;
        assert!(is_new(1, now - 60, now));
        assert!(!is_new(0, now - 60, now));
        assert!(is_new(2, now - NEW_FOR + 1, now));
        assert!(!is_new(2, now - NEW_FOR, now));
        // A sender's clock that's ahead.
        assert!(is_new(1, now + 60, now));
    }
}
