//! The sidebar: the account's views and labels, with words or, slim, as icons only.

use crate::{
    icons,
    settings::Layout,
    window::{HOVER, Mail, clear},
};
use wayemail_store::View;
use waykit::{
    ActiveTheme as _, Context, IntoElement, MotionDurationExt as _, Render, SharedString, Window,
    components::hover_scrollbar, div, ease_in_out, prelude::*, px, svg,
};

const VIEWS: [(View, &str, &[u8]); 6] = [
    (View::Inbox, "Inbox", icons::INBOX),
    (View::Starred, "Starred", icons::STAR),
    (View::Important, "Important", icons::IMPORTANT),
    (View::Sent, "Sent", icons::SEND),
    (View::Drafts, "Drafts", icons::DRAFT),
    (View::AllMail, "All Mail", icons::ARCHIVE),
];

/// What a view is called.
pub fn name(view: &View) -> SharedString {
    match view {
        View::Label(label) => label.clone().into(),
        view => VIEWS.iter().find(|(known, ..)| known == view).map_or("", |(_, name, _)| name).into(),
    }
}

/// What an icon without words is for, while the pointer is on it.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(px(7.))
            .rounded_smoothing(1.)
            .bg(theme.raised)
            .border_1()
            .border_color(theme.separator)
            .text_size(px(12.))
            .text_color(theme.label)
            .child(self.0.clone())
    }
}

impl Mail {
    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let (active, hover, accent, label, secondary) =
            (theme.control_active, theme.control_hover, theme.accent_hover, theme.label, theme.secondary_label);
        let item = |id: (&'static str, usize), view: View, text: SharedString, icon: &'static [u8], depth: usize, cx: &mut Context<Self>| {
            let here = self.view == view;
            // Mail one has written, or kept, isn't waiting to be read.
            let counted = !matches!(view, View::Sent | View::AllMail | View::Drafts);
            let unread = self.unread.get(&view).copied().filter(|_| counted);
            let full = name(&view);
            div()
                .id(id)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(if slim { 9. } else { 7. }))
                .rounded_smoothing(1.)
                .when(here, |this| this.bg(active))
                .when(!here, |this| {
                    this.bg(clear(hover))
                        .hover_style(move |style| style.bg(hover))
                        .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.go(view.clone(), cx)))
                .child(
                    svg()
                        .data(icon)
                        .flex_none()
                        .size(px(if slim { 18. } else { 16. }))
                        .text_color(if here { label } else { accent }),
                )
                .map(|this| {
                    if slim {
                        this.justify_center()
                            .size(px(36.))
                            .tooltip(move |_, cx| cx.new(|_| Tip(full.clone())).into())
                            .when(unread.is_some(), |this| {
                                this.child(div().absolute().top(px(5.)).right(px(5.)).size(px(7.)).rounded_full().bg(accent))
                            })
                    } else {
                        this.gap_2()
                            .h(px(28.))
                            .pr_2()
                            .pl(px(8. + 16. * depth as f32))
                            .child(div().flex_1().min_w_0().truncate().child(text))
                            .children(unread.map(|unread| {
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(if here { label } else { secondary })
                                    .child(unread.to_string())
                            }))
                    }
                })
        };
        let heading = |text: SharedString| {
            div()
                .flex_none()
                .px_2()
                .pt_3()
                .pb_1()
                .truncate()
                .text_size(px(11.))
                .font_weight(waykit::FontWeight::SEMIBOLD)
                .text_color(secondary)
                .child(text)
        };
        let views: Vec<_> = VIEWS
            .into_iter()
            .enumerate()
            .map(|(at, (view, name, icon))| item(("view", at), view, name.into(), icon, 0, cx))
            .collect();
        let labels: Vec<_> = self
            .labels
            .iter()
            .enumerate()
            .map(|(at, path)| {
                let (depth, last) = nested(path, &self.labels);
                item(("label", at), View::Label(path.clone()), last.to_owned().into(), icons::LABEL, depth, cx)
            })
            .collect();
        let account = self.settings.account.clone().unwrap_or_default();
        div()
            .relative()
            .group("sidebar-bar")
            .flex_none()
            .h_full()
            .w(px(if slim { 52. } else { 210. }))
            .child(
                div()
                    .id("sidebar")
                    .size_full()
                    .overflow_y_scroll()
                    .smooth_scroll()
                    .track_scroll(&self.sidebar_scroll)
                    .flex()
                    .flex_col()
                    .px_2()
                    .pb_2()
                    .when(slim, |this| this.items_center().gap_1().pt_1())
                    .when(!slim, |this| this.child(heading(account.into())))
                    .children(views)
                    .when(!slim && !labels.is_empty(), |this| this.child(heading("Labels".into())))
                    .when(slim && !labels.is_empty(), |this| {
                        this.child(div().flex_none().my_1().w(px(24.)).h(px(1.)).bg(theme.separator))
                    })
                    .children(labels),
            )
            .child(hover_scrollbar("sidebar-bar", &self.sidebar_scroll, cx))
    }
}

/// How deep a label is under others that are there, and what's left of its name: Gmail nests them
/// with `/`.
fn nested<'a>(path: &'a str, labels: &[String]) -> (usize, &'a str) {
    let (mut depth, mut from) = (0, 0);
    for (at, _) in path.match_indices('/') {
        if labels.iter().any(|label| label == &path[..at]) {
            depth += 1;
            from = at + 1;
        }
    }
    (depth, &path[from..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_nest_under_those_that_are_there() {
        let labels = ["Clients", "Clients/Invoices", "Clients/Invoices/2026", "a/b"].map(String::from);
        assert_eq!(nested("Clients", &labels), (0, "Clients"));
        assert_eq!(nested("Clients/Invoices", &labels), (1, "Invoices"));
        assert_eq!(nested("Clients/Invoices/2026", &labels), (2, "2026"));
        // Its parent has no mail, or isn't one: the whole name.
        assert_eq!(nested("a/b", &labels), (0, "a/b"));
    }
}
