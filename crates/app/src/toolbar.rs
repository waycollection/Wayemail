//! The toolbar, and the panels and menus that open from it.

use crate::{
    held::{Health, settings_of},
    icons,
    motion::arrive,
    thread::Verb,
    tip::tip,
    window::{HOVER, Mail, Panel, Scope, clear},
};
use jiff::{ToSpan as _, Zoned, civil::Weekday};
use wayemail_auth::Account;
use wayemail_store::View;
use waykit::{
    ActiveTheme as _, Anchor, AnyElement, Context, IntoElement, MotionDurationExt as _, SharedString, anchored,
    components::{Button, ButtonSize, ButtonStyle, Menu, MenuAlign, MenuItem, MenuPlacement, Spinner, hover_scrollbar},
    deferred, div, ease_in_out, point,
    prelude::*,
    px, svg,
};

/// When snoozed mail comes back: a name, how it's shown, and when.
fn snoozes(now: &Zoned) -> Vec<(&'static str, String, i64)> {
    let at = |days: i64, hour: i8| {
        let day = now.date().checked_add(days.days()).ok()?;
        day.at(hour, 0, 0, 0).to_zoned(now.time_zone().clone()).ok()
    };
    // On the day itself, the next one.
    let until = |weekday: Weekday| match i64::from(now.date().weekday().until(weekday)) {
        0 => 7,
        days => days,
    };
    let choices = [
        ("Later today", at(0, 18), "%H:%M"),
        ("Tomorrow", at(1, 8), "%a %H:%M"),
        ("This weekend", at(until(Weekday::Saturday), 8), "%a %H:%M"),
        ("Next week", at(until(Weekday::Monday), 8), "%a %b %-d, %H:%M"),
    ];
    choices
        .into_iter()
        .filter_map(|(name, when, shown)| {
            let when = when.filter(|when| when > now)?;
            Some((name, when.strftime(shown).to_string(), when.timestamp().as_second()))
        })
        .collect()
}

/// When a message can be sent later: a name, how it's shown, and when.
pub fn later(now: &Zoned) -> Vec<(&'static str, String, i64)> {
    let at = |days: i64, hour: i8| {
        let day = now.date().checked_add(days.days()).ok()?;
        day.at(hour, 0, 0, 0).to_zoned(now.time_zone().clone()).ok()
    };
    let monday = match i64::from(now.date().weekday().until(Weekday::Monday)) {
        0 => 7,
        days => days,
    };
    let hour = now.checked_add(1.hours()).ok();
    [("In an hour", hour), ("Tomorrow morning", at(1, 8)), ("Tomorrow afternoon", at(1, 13)), ("Monday morning", at(monday, 8))]
        .into_iter()
        .filter_map(|(name, when)| {
            let when = when?;
            Some((name, when.strftime("%a %H:%M").to_string(), when.timestamp().as_second()))
        })
        .collect()
}

impl Mail {
    pub fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let none = self.selected.is_empty();
        let (starred, unread) = (self.any_selected(|row| row.starred), self.any_selected(|row| row.unread > 0));
        let button = |id: &'static str, icon, label: &'static str, key: Option<&'static str>, enabled: bool, verb: Verb, cx: &mut Context<Self>| {
            let button = Button::icon_only(id, icon, label)
                .style(ButtonStyle::Plain)
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, _, cx| this.act(verb.clone(), cx)));
            tip(div().id((id, 0_usize)), label, key).child(button)
        };
        let first = match self.view {
            View::Inbox | View::Snoozed => button("archive", icons::ARCHIVE, "Archive", Some("E"), !none, Verb::Archive, cx),
            View::Spam => button("inbox", icons::INBOX, "Not spam", None, !none, Verb::Inbox, cx),
            _ => button("inbox", icons::INBOX, "Move to inbox", None, !none, Verb::Inbox, cx),
        };
        let panel = |id: &'static str, icon, label: &'static str, key: Option<&'static str>, enabled: bool, panel: Panel, cx: &mut Context<Self>| {
            let opens = panel.clone();
            let button = Button::icon_only(id, icon, label)
                .style(ButtonStyle::Plain)
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_panel(opens.clone(), cx)));
            tip(div().id((id, 0_usize)), label, key).relative().child(button)
        };
        let is = |panel: Panel| self.panel.as_ref() == Some(&panel);
        let (labels, snoozing, settings) = (is(Panel::Labels), is(Panel::Snooze), is(Panel::Settings));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(38.))
            .px_2()
            .child(first)
            .child(button("delete", icons::TRASH, "Delete", Some("#"), !none && self.view != View::Trash, Verb::Delete, cx))
            .child(button("spam", icons::SPAM, "Mark as spam", Some("!"), !none && self.view != View::Spam, Verb::Spam, cx))
            .child(match unread {
                true => button("read", icons::MAIL_OPEN, "Mark as read", Some("Shift I"), !none, Verb::Read, cx),
                false => button("unread", icons::MAIL, "Mark as unread", Some("Shift U"), !none, Verb::Unread, cx),
            })
            .child(match starred {
                true => button("star", icons::STAR, "Remove star", Some("S"), !none, Verb::Unstar, cx),
                false => button("star", icons::STAR, "Star", Some("S"), !none, Verb::Star, cx),
            })
            .child(
                panel("snooze", icons::CLOCK, "Snooze", Some("B"), !none, Panel::Snooze, cx)
                    .when(snoozing, |this| this.child(self.snooze_menu(cx))),
            )
            .child(
                panel("labels", icons::LABEL, "Labels", Some("L"), !none, Panel::Labels, cx)
                    .when(labels, |this| this.child(self.labels_panel(cx))),
            )
            .child(div().flex_1().min_w_0())
            .child(self.status(cx))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .w(px((self.width * 0.24).clamp(150., 290.)))
                    .child(svg().data(icons::SEARCH).flex_none().size(px(15.)).text_color(cx.theme().secondary_label))
                    .child(div().flex_1().min_w_0().child(self.search_field.clone())),
            )
            .child(
                tip(div().id("refresh-tip"), "Look for new mail", Some("Ctrl R")).child(
                    Button::icon_only("refresh", icons::REFRESH, "Look for new mail")
                        .style(ButtonStyle::Plain)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            )
            .child(
                panel("settings", icons::SETTINGS, "Settings", None, true, Panel::Settings, cx)
                    .when(settings, |this| {
                        let content = self.settings_panel(cx);
                        this.child(self.popover(content, true, cx))
                    }),
            )
    }

    /// A panel under what it's put in: glass, at most three quarters of the window tall, as
    /// Wayplorer's.
    pub fn popover(&self, content: AnyElement, right: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let this = cx.entity().downgrade();
        let inner = div()
            .id("popover-scroll")
            .max_h(px(self.height * 0.75))
            .overflow_y_scroll()
            .smooth_scroll()
            .track_scroll(&self.panel_scroll)
            .p_3()
            .child(content);
        let panel = div()
            .id("popover")
            .relative()
            .group("popover-bar")
            .rounded(px(14.))
            .rounded_smoothing(1.)
            .bg(theme.glass)
            .backdrop_blur(px(30.))
            .border_1()
            .border_color(theme.separator)
            .shadow_lg()
            .occlude()
            .text_size(px(13.))
            .on_mouse_down_out(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    // An alert over it isn't outside it.
                    if this.removing.is_none() {
                        this.close_panel();
                        cx.notify();
                    }
                })
                .ok();
            })
            .child(inner)
            .child(hover_scrollbar("popover-bar", &self.panel_scroll, cx));
        div().absolute().bottom_0().map(|this| if right { this.right_0() } else { this.left_0() }).child(
            deferred(
                anchored()
                    .anchor(if right { Anchor::TopRight } else { Anchor::TopLeft })
                    .offset(point(px(0.), px(8.)))
                    .snap_to_window_with_margin(px(8.))
                    // From the button it belongs to.
                    .child(arrive(panel, "popover-in", -8.)),
            )
            .priority(2_000),
        )
    }

    fn snooze_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        let items = snoozes(&Zoned::now()).into_iter().map(|(name, shown, until)| {
            let this = this.clone();
            let when = shown.clone();
            MenuItem::new(format!("{name}, {shown}"), move |_, cx| {
                this.update(cx, |this, cx| this.snooze(until, &when, cx)).ok();
            })
            .icon(icons::CLOCK)
        });
        self.menu("snooze-menu", items.collect(), cx)
    }

    fn menu(&self, id: &'static str, items: Vec<MenuItem>, cx: &mut Context<Self>) -> Menu {
        let this = cx.entity().downgrade();
        Menu::new(id)
            .placement(MenuPlacement::Below)
            .align(MenuAlign::Start)
            // At most two thirds of the window tall, the rest scrolling.
            .max_height(self.height * 0.65 - 12.)
            .items(items)
            .opened_at(self.panel_since.1)
            .on_dismiss(move |_, cx| {
                this.update(cx, |this, cx| {
                    this.close_panel();
                    cx.notify();
                })
                .ok();
            })
    }

    /// The labels of the accounts the selection is in, those it all has checked, and a field for
    /// a new one.
    fn labels_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (hover, accent, secondary) = (theme.control_hover, theme.readable(theme.accent_hover), theme.secondary_label);
        let keys: Vec<_> = self.selected.iter().copied().take(50).collect();
        let mut on: Vec<Vec<String>> = Vec::new();
        for (account, thrid) in &keys {
            if let Some(held) = self.held.get(*account)
                && let Ok(messages) = held.store.messages(self.view.folder(), *thrid)
            {
                on.push(messages.into_iter().flat_map(|message| message.labels).collect());
            }
        }
        let mut labels: Vec<String> = self
            .held
            .iter()
            .enumerate()
            .filter(|(at, _)| keys.iter().any(|key| key.0 == *at))
            .flat_map(|(_, held)| held.labels.clone())
            .collect();
        labels.sort_by_key(|label| label.to_lowercase());
        labels.dedup();
        let rows: Vec<_> = labels
            .into_iter()
            .enumerate()
            .map(|(at, label)| {
                let has = !on.is_empty() && on.iter().all(|labels| labels.contains(&label));
                let verb = Verb::Label(label.clone(), !has);
                div()
                    .id(("label-choice", at))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(7.))
                    .rounded_smoothing(1.)
                    .bg(clear(hover))
                    .hover_style(move |style| style.bg(hover))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                    .child(svg().data(if has { icons::CHECK } else { icons::LABEL }).flex_none().size(px(15.)).text_color(if has { accent } else { secondary }))
                    .child(div().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(verb.clone(), cx)))
            })
            .collect();
        let content = div().w(px(230.)).flex().flex_col().gap(px(1.)).children(rows).child(div().pt_1p5().child(self.new_label.clone()));
        self.popover(content.into_any_element(), false, cx)
    }

    /// How the sync is doing, when there's something to say.
    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let secondary = cx.theme().secondary_label;
        let line = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .pr_2()
            .text_size(px(12.))
            .text_color(secondary);
        let text = |text: SharedString| div().min_w_0().truncate().child(text);
        if self.busy {
            return line.child(Spinner::new("busy").size(ButtonSize::Mini)).child(text("Doing that to all of them".into()));
        }
        if let Some(what) = &self.unreadable {
            return line.child(text(what.clone()));
        }
        // One at a time, what asks for something first.
        let rank = |health: &Health| match health {
            Health::SignInAgain => 0,
            Health::NoKeyring => 1,
            Health::Problem(_) => 2,
            Health::First { .. } => 3,
            Health::Offline => 4,
            Health::Good => 5,
        };
        let Some(held) = self.held.iter().min_by_key(|held| rank(&held.health)) else {
            return line;
        };
        let address = held.address.clone();
        let of = match settings_of(&self.settings.accounts, &address) {
            Some(account) if self.held.len() > 1 => format!("{}: ", account.shown()),
            _ => String::new(),
        };
        match &held.health {
            Health::Good => line,
            Health::First { done, total } => line
                .child(Spinner::new("syncing").size(ButtonSize::Mini))
                .child(text(format!("{of}Getting your mail, {done} of {total}").into())),
            Health::Offline => line
                .child(svg().data(icons::OFFLINE).size(px(14.)).flex_none().text_color(secondary))
                .child(text(format!("{of}Offline. What you do is sent when you're back").into())),
            Health::Problem(what) => line.child(text(format!("{of}{what}").into())),
            Health::NoKeyring => line
                .child(text(format!("{of}Your sign-in is in the keyring, which is locked or missing").into()))
                .child(
                    Button::new("try-keyring", "Try again")
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| this.restart(&address, cx))),
                ),
            Health::SignInAgain => line.child(text(format!("{of}Google asks you to sign in again").into())).child(
                Button::new("sign-in-again", "Sign in")
                    .style(ButtonStyle::Prominent)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sign_in(Some(Account { address: address.clone() }), cx);
                    })),
            ),
        }
    }

    /// The right-click menu of the selection, and what's done to the whole list.
    pub fn menu_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Panel::Menu(at)) = self.panel else {
            return None;
        };
        let (starred, unread) = (self.any_selected(|row| row.starred), self.any_selected(|row| row.unread > 0));
        let this = cx.entity().downgrade();
        let item = |label: &'static str, icon, verb: Verb| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |this, cx| this.act(verb.clone(), cx)).ok();
            })
            .icon(icon)
        };
        let opens = |label: &'static str, icon, panel: Panel| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |this, cx| {
                    this.panel = Some(panel.clone());
                    cx.notify();
                })
                .ok();
            })
            .icon(icon)
        };
        let mut items = vec![match self.view {
            View::Inbox | View::Snoozed => item("Archive", icons::ARCHIVE, Verb::Archive),
            View::Spam => item("Not spam", icons::INBOX, Verb::Inbox),
            _ => item("Move to inbox", icons::INBOX, Verb::Inbox),
        }];
        items.push(match unread {
            true => item("Mark as read", icons::MAIL_OPEN, Verb::Read),
            false => item("Mark as unread", icons::MAIL, Verb::Unread),
        });
        items.push(match starred {
            true => item("Remove star", icons::STAR, Verb::Unstar),
            false => item("Star", icons::STAR, Verb::Star),
        });
        items.push(opens("Labels…", icons::LABEL, Panel::Labels));
        items.push(opens("Snooze…", icons::CLOCK, Panel::Snooze));
        if self.view != View::Spam {
            items.push(item("Mark as spam", icons::SPAM, Verb::Spam));
        }
        if self.view != View::Trash {
            items.push(item("Delete", icons::TRASH, Verb::Delete));
        }
        let menu = self.menu("thread-menu", items, cx);
        Some(div().absolute().left(at.x).top(at.y - px(8.)).child(menu).into_any_element())
    }

    /// What can be done to the whole list at once.
    pub fn list_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        let mut items = vec![{
            let this = this.clone();
            MenuItem::new("Select all", move |_, cx| {
                this.update(cx, |this, cx| this.select_all(cx)).ok();
            })
            .icon(icons::CHECK)
        }];
        items.push(
            MenuItem::new("Mark all as read", move |_, cx| {
                this.update(cx, |this, cx| {
                    let keys = this.threads.clone();
                    this.act_on(keys, Verb::Read, cx);
                })
                .ok();
            })
            .icon(icons::MAIL_OPEN),
        );
        self.menu("list-menu", items, cx).align(MenuAlign::End)
    }

    /// The name of what's listed, with the account's when there are several.
    pub fn title(&self) -> SharedString {
        if self.search.is_some() {
            return "Search".into();
        }
        let view = crate::sidebar::name(&self.view);
        match self.scope {
            Scope::Every if self.held.len() > 1 && self.view == View::Inbox => "All Inboxes".into(),
            _ => view,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(now: &str) -> Vec<(&'static str, String)> {
        let now: Zoned = format!("{now}[Asia/Riyadh]").parse().unwrap();
        snoozes(&now).into_iter().map(|(name, shown, _)| (name, shown)).collect()
    }

    #[test]
    fn snoozing_offers_only_what_is_ahead() {
        // A Tuesday.
        assert_eq!(
            at("2026-12-22T11:00:00"),
            [
                ("Later today", "18:00".into()),
                ("Tomorrow", "Wed 08:00".into()),
                ("This weekend", "Sat 08:00".into()),
                ("Next week", "Mon Dec 28, 08:00".into()),
            ]
        );
        assert_eq!(at("2026-12-22T19:00:00")[0].0, "Tomorrow");
        // On a Saturday and a Monday, the next one.
        assert_eq!(at("2026-12-26T09:00:00")[2].1, "Sat 08:00");
        assert_eq!(at("2026-12-28T09:00:00")[3].1, "Mon Jan 4, 08:00");
    }
}
