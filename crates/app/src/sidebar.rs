//! The sidebar: the account's views and labels, with words or, slim, as icons only.

use crate::{
    held::settings_of,
    icons,
    outbox::Waiting,
    settings::Layout,
    tip::tip,
    window::{HOVER, PICKED, Mail, Panel, Scope, clear},
};
use wayemail_store::View;
use waykit::{
    ActiveTheme as _, AnyElement, Context, FontWeight, IntoElement, MotionDurationExt as _, SharedString,
    components::{Button, ButtonSize, ButtonStyle, hover_scrollbar}, div, ease_in_out, prelude::*, px, rgb, svg,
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
        let separator = theme.separator;
        let scope = self.scope;
        let mut items: Vec<AnyElement> = Vec::new();
        for (view, ..) in VIEWS {
            items.push(self.place(scope, view, 0, cx).into_any_element());
        }
        items.extend(self.outbox_row(cx));
        let labels = self.shown_labels();
        if !labels.is_empty() {
            items.push(div().flex_none().my_1p5().mx_2().when(slim, |this| this.w(px(24.))).h(px(1.)).bg(separator).into_any_element());
        }
        for label in &labels {
            let (depth, _) = nested(label, &labels);
            items.push(self.place(scope, View::Label(label.clone()), depth, cx).into_any_element());
        }
        let write = if slim {
            Button::icon_only("compose", icons::COMPOSE, "New message").style(ButtonStyle::Prominent).size(ButtonSize::ExtraLarge)
        } else {
            Button::new("compose", "New message").icon(icons::COMPOSE).style(ButtonStyle::Prominent).size(ButtonSize::Large).full_width(true)
        };
        let write = write.on_click(cx.listener(|this, _, _, cx| this.write(vec![], String::new(), cx)));
        div()
            .flex_none()
            .h_full()
            .w(px(self.sidebar_width()))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(slim, |this| this.items_center())
                    .child(self.account_button(cx))
                    .child(tip(div().id("compose-tip"), "New message", Some("C")).child(write)),
            )
            .child(
                div()
                    .relative()
                    .group("sidebar-bar")
                    .flex_1()
                    .min_h_0()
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
                            .when(slim, |this| this.items_center().gap_1())
                            .children(items),
                    )
                    .child(hover_scrollbar("sidebar-bar", &self.sidebar_scroll, cx)),
            )
    }

    /// The labels of the accounts shown, each once.
    fn shown_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self.shown_accounts().into_iter().flat_map(|at| self.held[at].labels.clone()).collect();
        if self.scope == Scope::Every {
            labels.sort_by_key(|label| label.to_lowercase());
            labels.dedup();
        }
        labels
    }

    /// Whose mail is shown. A click offers the others.
    fn account_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let (hover, active, secondary) = (theme.control_hover, theme.control_active, theme.secondary_label);
        let open = self.panel == Some(Panel::Accounts);
        let (name, about) = match self.scope {
            Scope::Every => ("All accounts".to_owned(), format!("{} accounts", self.held.len())),
            Scope::One(at) => {
                let address = self.held.get(at).map(|held| held.address.clone()).unwrap_or_default();
                let shown = settings_of(&self.settings.accounts, &address).map_or(address.clone(), |account| account.shown().to_owned());
                let about = if shown == address { String::new() } else { address };
                (shown, about)
            }
        };
        let button = div()
            .id("account-button")
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(9.))
            .rounded_smoothing(1.)
            .cursor_pointer()
            .bg(if open { active } else { clear(hover) })
            .hover_style(move |style| style.bg(hover))
            .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Accounts, cx)))
            .child(self.account_mark(self.scope, if slim { 28. } else { 24. }));
        let button = if slim {
            tip(button.p_1(), name, None)
        } else {
            button
                .w_full()
                .h(px(38.))
                .px_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                        .when(!about.is_empty(), |this| this.child(div().truncate().text_size(px(11.)).text_color(secondary).child(about))),
                )
                .child(svg().data(icons::CHEVRON_DOWN).flex_none().size(px(13.)).text_color(secondary))
        };
        button.when(open, |this| this.child(self.accounts_panel(cx)))
    }

    /// An account's color with its first letter, or everyone's together.
    fn account_mark(&self, scope: Scope, size: f32) -> impl IntoElement + use<> {
        let round = div().flex_none().size(px(size)).rounded_full().flex().items_center().justify_center();
        let account = match scope {
            Scope::One(at) => self.held.get(at).and_then(|held| settings_of(&self.settings.accounts, &held.address)),
            Scope::Every => None,
        };
        match account {
            Some(account) => {
                let letter = account.shown().chars().find(|letter| letter.is_alphanumeric()).map(|letter| letter.to_uppercase().to_string());
                round
                    .bg(rgb(account.rgb()))
                    .text_color(rgb(0x00_00_00))
                    .text_size(px(size * 0.46))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(letter.unwrap_or_default())
            }
            None => round.bg(rgb(0x3a_3a_3c)).child(svg().data(icons::INBOX).size(px(size * 0.58)).text_color(rgb(0xff_ff_ff))),
        }
    }

    fn accounts_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (hover, accent, secondary, separator) = (theme.control_hover, theme.readable(theme.accent_hover), theme.secondary_label, theme.separator);
        let row = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2p5()
                .h(px(40.))
                .px_2()
                .rounded(px(8.))
                .rounded_smoothing(1.)
                .cursor_pointer()
                .bg(clear(hover))
                .hover_style(move |style| style.bg(hover))
                .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
        };
        let check = |on: bool| on.then(|| svg().data(icons::CHECK).flex_none().size(px(15.)).text_color(accent));
        let choose = |scope: Scope, name: String, about: String, unread: u32, cx: &mut Context<Self>| {
            row(format!("choose-{scope:?}").into())
                .child(self.account_mark(scope, 26.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name))
                        .when(!about.is_empty(), |this| this.child(div().truncate().text_size(px(11.)).text_color(secondary).child(about))),
                )
                .when(unread > 0, |this| this.child(div().flex_none().text_size(px(12.)).text_color(secondary).child(unread.to_string())))
                .children(check(self.scope == scope))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.go(scope, View::Inbox, cx);
                }))
                .into_any_element()
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let unread = |at: usize| self.held[at].unread.get(&View::Inbox).copied().unwrap_or(0);
        if self.held.len() > 1 {
            let whole = (0..self.held.len()).map(unread).sum();
            rows.push(choose(Scope::Every, "All accounts".into(), String::new(), whole, cx));
        }
        for (at, held) in self.held.iter().enumerate() {
            let shown = settings_of(&self.settings.accounts, &held.address).map_or(held.address.clone(), |account| account.shown().to_owned());
            let about = if shown == held.address { String::new() } else { held.address.clone() };
            rows.push(choose(Scope::One(at), shown, about, unread(at), cx));
        }
        let does = |id: &'static str, icon: &'static [u8], text: String| {
            row(id.into())
                .h(px(32.))
                .child(div().flex_none().w(px(26.)).flex().justify_center().child(svg().data(icon).size(px(16.)).text_color(secondary)))
                .child(div().min_w_0().truncate().child(text))
        };
        let leave = match self.scope {
            Scope::One(at) => self.held.get(at).map(|held| held.address.clone()),
            Scope::Every => None,
        };
        let content = div()
            .w(px(250.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(rows)
            .child(div().my_1().h(px(1.)).bg(separator))
            .child(does("add", icons::PLUS, "Add account".into()).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.sign_in(None, cx);
            })))
            .children(leave.map(|address| {
                let name = crate::settings::settings_name(&self.settings, &address);
                does("leave", icons::LEAVE, format!("Log out of {name}")).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.panel = None;
                    this.removing = Some(address.clone());
                    cx.notify();
                }))
            }));
        self.popover(content.into_any_element(), false, cx)
    }

    /// Leads to what isn't out yet, while there's something: marked if it can't go by itself.
    fn outbox_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting: usize = self.held.iter().map(|held| held.waiting.len()).sum();
        if waiting == 0 {
            return None;
        }
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let stuck = self.held.iter().any(|held| held.waiting.iter().any(Waiting::is_stuck));
        let (hover, open) = (theme.control_hover, self.is_outbox_open());
        let color = if stuck { theme.red } else { theme.readable(theme.accent_hover) };
        let row = div()
            .id("outbox")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(if slim { 9. } else { 7. }))
            .rounded_smoothing(1.)
            .bg(if open { theme.control_active } else { clear(hover) })
            .hover_style(move |style| style.bg(hover))
            .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Outbox, cx)))
            .child(svg().data(icons::OUTBOX).flex_none().size(px(if slim { 18. } else { 16. })).text_color(color));
        let row = if slim {
            tip(row, "Outbox", None).justify_center().size(px(36.))
        } else {
            row.gap_2()
                .h(px(28.))
                .px_2()
                .child(div().flex_1().child("Outbox"))
                .child(div().flex_none().text_size(px(12.)).text_color(color).child(waiting.to_string()))
        };
        Some(row.when(open, |this| this.child(self.outbox_panel(cx))).into_any_element())
    }

    /// One place to go to: a view of an account, or every inbox.
    fn place(&self, scope: Scope, view: View, depth: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let slim = self.settings.layout == Layout::SlimSidebar;
        let (active, hover, accent, label, secondary) =
            (theme.control_active, theme.control_hover, theme.readable(theme.accent_hover), theme.label, theme.secondary_label);
        let here = self.scope == scope && self.view == view && self.search.is_none();
        let icon = VIEWS.iter().find(|(known, ..)| *known == view).map_or(icons::LABEL, |(.., icon)| *icon);
        let full = name(&view);
        let shown: SharedString = match &view {
            View::Label(path) => nested(path, &self.shown_labels()).1.to_owned().into(),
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
            .bg(if here { active } else { clear(hover) })
            .when(!here, |this| this.hover_style(move |style| style.bg(hover)))
            .transitions(move |transitions| transitions.bg(if here { PICKED } else { HOVER }.with_easing(ease_in_out)))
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
