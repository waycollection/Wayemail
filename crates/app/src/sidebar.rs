//! The sidebar: the account's views and labels, with words or, slim, as icons only.

use crate::{
    held::settings_of,
    icons,
    settings::{COLORS, Layout},
    tip::tip,
    window::{HOVER, Mail, Scope, clear},
};
use wayemail_store::View;
use waykit::{
    ActiveTheme as _, AnyElement, Context, FontWeight, IntoElement, MotionDurationExt as _, SharedString,
    components::hover_scrollbar, div, ease_in_out, prelude::*, px, rgb, svg,
};

const VIEWS: [(View, &str, &[u8]); 10] = [
    (View::Inbox, "Inbox", icons::INBOX),
    (View::Starred, "Starred", icons::STAR),
    (View::Snoozed, "Snoozed", icons::CLOCK),
    (View::Important, "Important", icons::IMPORTANT),
    (View::Sent, "Sent", icons::SEND),
    (View::Drafts, "Drafts", icons::DRAFT),
    (View::Archived, "Archived", icons::ARCHIVE),
    (View::AllMail, "All Mail", icons::MAIL),
    (View::Spam, "Spam", icons::SPAM),
    (View::Trash, "Trash", icons::TRASH),
];

/// What a view is called.
pub fn name(view: &View) -> SharedString {
    match view {
        View::Label(label) => label.clone().into(),
        view => VIEWS.iter().find(|(known, ..)| known == view).map_or("", |(_, name, _)| name).into(),
    }
}

impl Mail {
    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let (separator, secondary) = (theme.separator, theme.secondary_label);
        let several = self.held.len() > 1;
        let mut items: Vec<AnyElement> = Vec::new();
        if several {
            items.push(self.place(Scope::Every, View::Inbox, 0, cx).into_any_element());
        }
        for (at, held) in self.held.iter().enumerate() {
            let account = settings_of(&self.settings.accounts, &held.address);
            let color = rgb(account.map_or(COLORS[0], |account| account.rgb()));
            if slim {
                if several {
                    items.push(div().flex_none().my_1().size(px(8.)).rounded_full().bg(color).into_any_element());
                }
            } else {
                items.push(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(secondary)
                        .when(several, |this| this.child(div().flex_none().size(px(7.)).rounded_full().bg(color)))
                        .child(div().min_w_0().truncate().child(account.map_or(held.address.as_str(), |account| account.shown()).to_owned()))
                        .into_any_element(),
                );
            }
            for (view, ..) in VIEWS {
                items.push(self.place(Scope::One(at), view, 0, cx).into_any_element());
            }
            if !held.labels.is_empty() {
                items.push(div().flex_none().my_1p5().mx_2().when(slim, |this| this.w(px(24.))).h(px(1.)).bg(separator).into_any_element());
            }
            for label in &held.labels {
                let (depth, _) = nested(label, &held.labels);
                items.push(self.place(Scope::One(at), View::Label(label.clone()), depth, cx).into_any_element());
            }
        }
        div()
            .relative()
            .group("sidebar-bar")
            .flex_none()
            .h_full()
            .w(px(self.sidebar_width()))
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
                    .children(items),
            )
            .child(hover_scrollbar("sidebar-bar", &self.sidebar_scroll, cx))
    }

    /// One place to go to: a view of an account, or every inbox.
    fn place(&self, scope: Scope, view: View, depth: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let (active, hover, accent, label, secondary) =
            (theme.control_active, theme.control_hover, theme.accent_hover, theme.label, theme.secondary_label);
        let here = self.scope == scope && self.view == view;
        let icon = VIEWS.iter().find(|(known, ..)| *known == view).map_or(icons::LABEL, |(.., icon)| *icon);
        let full = match scope {
            Scope::Every => "All Inboxes".into(),
            Scope::One(_) => name(&view),
        };
        let shown: SharedString = match (&view, scope) {
            (View::Label(path), Scope::One(at)) => nested(path, &self.held[at].labels).1.to_owned().into(),
            _ => full.clone(),
        };
        // What one wrote, threw away or put aside isn't waiting to be read.
        let counted = !matches!(view, View::Sent | View::AllMail | View::Drafts | View::Trash | View::Archived);
        let unread: u32 = match scope {
            _ if !counted => 0,
            Scope::Every => self.held.iter().filter_map(|held| held.unread.get(&view)).sum(),
            Scope::One(at) => self.held[at].unread.get(&view).copied().unwrap_or(0),
        };
        let row = div()
            .id(SharedString::from(format!("{scope:?} {view:?}")))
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
            .on_click(cx.listener(move |this, _, _, cx| this.go(scope, view.clone(), cx)))
            .child(
                svg()
                    .data(icon)
                    .flex_none()
                    .size(px(if slim { 18. } else { 16. }))
                    .text_color(if here { label } else { accent }),
            );
        if slim {
            return tip(row, full, None).justify_center().size(px(36.)).when(unread > 0, |this| {
                this.child(div().absolute().top(px(5.)).right(px(5.)).size(px(7.)).rounded_full().bg(accent))
            });
        }
        row.gap_2()
            .h(px(28.))
            .pr_2()
            .pl(px(8. + 16. * depth as f32))
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .when(unread > 0, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(if here { label } else { secondary })
                        .child(unread.to_string()),
                )
            })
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
