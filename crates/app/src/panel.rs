//! The settings.

use crate::{
    settings::{COLORS, Layout, Notify, Pictures, settings_name},
    window::{Editing, Mail},
};
use waykit::{
    ActiveTheme as _, AnyElement, Context, FontWeight, IntoElement, SharedString, WeakEntity, App,
    components::{
        Alert, AlertButton, AlertRole, Button, ButtonSize, ButtonStyle, SegmentedControl, TextArea, TextAreaEvent, Toggle,
    },
    div,
    prelude::*,
    px, rgb,
};

/// The width of what's in the panel.
const INNER: f32 = 330.;

/// A control for a few choices, over the whole width.
fn choices<T: Copy + PartialEq + 'static>(
    id: impl Into<waykit::ElementId>,
    label: &'static str,
    all: &'static [T],
    name: fn(T) -> &'static str,
    picked: T,
    pick: impl Fn(T, &mut App) + 'static,
) -> SegmentedControl {
    let names: Vec<&str> = all.iter().map(|choice| name(*choice)).collect();
    let at = all.iter().position(|choice| *choice == picked).unwrap_or(0);
    SegmentedControl::new(id, names, at)
        .segment_width((INNER - 8.) / all.len() as f32)
        .label(label)
        .on_pick(move |at, _, cx| pick(all[at], cx))
}

impl Mail {
    /// Changes the settings, and keeps them.
    fn set(this: &WeakEntity<Self>, cx: &mut App, change: impl FnOnce(&mut Self)) {
        this.update(cx, |this, cx| {
            change(this);
            this.save_settings(cx);
            cx.notify();
        })
        .ok();
    }

    pub fn settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let secondary = theme.secondary_label;
        let this = cx.entity().downgrade();
        let heading = |text: &'static str| {
            div().pt_2().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(secondary).child(text)
        };
        let note = |text: SharedString| div().text_size(px(12.)).text_color(secondary).child(text);
        let switch = |id: &'static str, text: &'static str, on: bool, set: fn(&mut Self, bool)| {
            let this = this.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(26.))
                .child(text)
                .child(Toggle::new(id, on).label(text).on_change(move |on, _, cx| Self::set(&this, cx, |mail| set(mail, on))))
        };
        let weak = || this.clone();
        let layout = {
            let this = weak();
            choices("layout", "Layout", Layout::ALL, Layout::name, self.settings.layout, move |layout, cx| {
                this.update(cx, |this, cx| this.set_layout(layout, cx)).ok();
            })
        };
        let pictures = {
            let this = weak();
            choices("pictures", "Pictures", Pictures::ALL, Pictures::name, self.settings.pictures, move |pictures, cx| {
                Self::set(&this, cx, |mail| mail.settings.pictures = pictures);
            })
        };
        const DELAYS: &[u32] = &[0, 5, 10, 20, 30];
        let delay = {
            let this = weak();
            let shown = |seconds: u32| match seconds {
                0 => "Off",
                5 => "5 s",
                10 => "10 s",
                20 => "20 s",
                _ => "30 s",
            };
            choices("undo-send", "Undo send", DELAYS, shown, self.settings.undo_send, move |seconds, cx| {
                Self::set(&this, cx, |mail| mail.settings.undo_send = seconds);
            })
        };
        let accounts: Vec<_> = (0..self.settings.accounts.len()).map(|at| self.account_row(at, cx).into_any_element()).collect();
        let zoom = SharedString::from(format!("{:.0}%", self.settings.zoom * 100.));
        div()
            .w(px(INNER))
            .flex()
            .flex_col()
            .gap_2()
            .child(heading("Accounts").pt_0())
            .children(accounts)
            .child(div().flex().child(
                Button::new("add-account", "Add account").on_click(cx.listener(|this, _, _, cx| this.sign_in(None, cx))),
            ))
            .child(heading("Window"))
            .child(layout)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Zoom")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(Button::new("zoom-out", "−").on_click(cx.listener(|this, _, window, cx| this.zoom(-1, window, cx))))
                            .child(div().w(px(46.)).text_center().child(zoom))
                            .child(Button::new("zoom-in", "+").on_click(cx.listener(|this, _, window, cx| this.zoom(1, window, cx)))),
                    ),
            )
            .child(heading("Reading"))
            .child(div().flex().items_center().justify_between().child("Message zoom").child(self.message_zoom("settings", cx)))
            .child("Pictures from the internet")
            .child(pictures)
            .child(note("Loading a picture tells its sender that you opened the message.".into()))
            .child(switch("plain", "Plain text first", self.settings.plain, |mail, on| mail.settings.plain = on))
            .child(switch("darken", "Darken light messages", self.settings.darken, |mail, on| mail.settings.darken = on))
            .child(heading("Sorting"))
            .child(switch("sorting", "What matters most first", self.settings.sorting, |mail, on| mail.settings.sorting = on))
            .child(switch("ai", "One-line summaries", self.settings.ai, |mail, on| {
                mail.settings.ai = on;
                mail.sum_up();
            }))
            .child(note(self.about_summaries()))
            .when(!self.settings.ai && crate::summaries::size().1, |this| {
                this.child(div().flex().child(Button::new("remove-model", "Delete the model").size(ButtonSize::Small).on_click(cx.listener(
                    |_, _, _, cx| {
                        crate::summaries::remove();
                        cx.notify();
                    },
                ))))
            })
            .child(heading("Sending"))
            .child("Time to undo a sent message")
            .child(delay)
            .child(heading("Getting mail"))
            .child(switch("background", "Keep getting mail with the window closed", self.settings.background, |mail, on| {
                mail.settings.background = on;
            }))
            .child(switch("session", "Start with your session, without a window", crate::places::starts_with_session(), |_, on| {
                if let Err(error) = crate::places::start_with_session(on) {
                    eprintln!("wayemail: starting with the session couldn't be changed: {error}");
                }
            }))
            .child(
                div().flex().pt_1().child(
                    Button::new("quit", "Quit Wayemail").on_click(|_, _, cx| cx.quit()),
                ),
            )
            .into_any_element()
    }

    fn about_summaries(&self) -> SharedString {
        use crate::summaries::State;
        let (size, here) = crate::summaries::size();
        let size = size / 1_000_000;
        match &self.summing {
            State::Getting { done, .. } => format!("Downloading the model: {} of {size} MB", done / 1_000_000).into(),
            State::Failed(why) => why.clone().into(),
            State::Ready => "Written on this computer by Qwen3 0.6B (Apache 2.0). Your mail goes nowhere for it.".into(),
            State::Off if here => "By a small model on this computer. Your mail goes nowhere for it.".into(),
            State::Off => format!("By a small model on this computer: Qwen3 0.6B (Apache 2.0), a {size} MB download from Hugging Face. Your mail goes nowhere for it.").into(),
        }
    }

    /// An account: its name, and once clicked, what can be set of it.
    fn account_row(&mut self, at: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary_label;
        let account = self.settings.accounts[at].clone();
        let this = cx.entity().downgrade();
        let editing = self.editing.as_ref().filter(|editing| editing.address == account.address);
        let address = account.address.clone();
        let row = div()
            .id(("account", at))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .child(div().flex_none().size(px(10.)).rounded_full().bg(rgb(account.rgb())))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(account.shown().to_owned()))
                    .when(!account.name.trim().is_empty(), |this| {
                        this.child(div().truncate().text_size(px(12.)).text_color(secondary).child(account.address.clone()))
                    }),
            )
            .child(div().flex_none().text_size(px(12.)).text_color(secondary).child(if editing.is_some() { "Done" } else { "Edit" }))
            .on_click(cx.listener(move |this, _, _, cx| this.edit_account(&address, cx)));
        let card = div().p_2p5().rounded(px(10.)).rounded_smoothing(1.).bg(theme.control).flex().flex_col().gap_2().child(row);
        let Some(editing) = editing else {
            return card;
        };
        let label = |text: &'static str| div().text_size(px(12.)).text_color(secondary).child(text);
        let ring = theme.label;
        let colors = COLORS.iter().enumerate().map(|(color, shown)| {
            let this = this.clone();
            let picked = account.color == color;
            div()
                .id(("color", color))
                .size(px(20.))
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(*shown))
                .when(picked, |this| this.border_2().border_color(ring))
                .on_click(move |_, _, cx| Self::set(&this, cx, |mail| mail.settings.accounts[at].color = color))
        });
        let names = Notify::ALL.iter().map(|choice| choice.name());
        let picked = Notify::ALL.iter().position(|choice| *choice == account.notify).unwrap_or(0);
        let notify = {
            let this = this.clone();
            SegmentedControl::new("notify", names, picked)
                .segment_width((INNER - 28.) / 4.)
                .label("Notifications")
                .on_pick(move |choice, _, cx| Self::set(&this, cx, |mail| mail.settings.accounts[at].notify = Notify::ALL[choice]))
        };
        let removed = account.address.clone();
        card.child(label("Name"))
            .child(editing.name.clone())
            .child(label("Color"))
            .child(div().flex().gap_2().children(colors))
            .child(label("Notifications"))
            .child(notify)
            .child(label("Signature"))
            .child(editing.signature.clone())
            .child(div().flex().pt_1().child(
                Button::new("remove-account", "Log out").style(ButtonStyle::Destructive).size(ButtonSize::Regular).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.removing = Some(removed.clone());
                        cx.notify();
                    }),
                ),
            ))
    }

    /// Opens an account's settings, or closes them if they are.
    fn edit_account(&mut self, address: &str, cx: &mut Context<Self>) {
        cx.notify();
        if self.editing.take().is_some_and(|editing| editing.address == address) {
            return;
        }
        let Some(account) = self.settings.accounts.iter().find(|account| account.address == address).cloned() else {
            return;
        };
        let name = cx.new(|cx| TextArea::single_line(cx).placeholder("Such as Work or Personal"));
        let signature = cx.new(|cx| TextArea::new(cx).placeholder("Put under what you write").max_lines(6));
        name.update(cx, |field, cx| field.set_text(&account.name, cx));
        signature.update(cx, |field, cx| field.set_text(&account.signature, cx));
        for (field, named) in [(&name, true), (&signature, false)] {
            let address = address.to_owned();
            cx.subscribe(field, move |this, field, event: &TextAreaEvent, cx| {
                if *event == TextAreaEvent::Changed {
                    let text = field.read(cx).text(cx);
                    if let Some(account) = this.settings.accounts.iter_mut().find(|account| account.address == address) {
                        *(if named { &mut account.name } else { &mut account.signature }) = text;
                        this.save_settings(cx);
                        cx.notify();
                    }
                }
            })
            .detach();
        }
        self.editing = Some(Editing { address: address.to_owned(), name, signature });
    }

    pub fn removing_alert(&self, cx: &mut Context<Self>) -> Option<Alert> {
        let address = self.removing.clone()?;
        let this = cx.entity().downgrade();
        let cancel = this.clone();
        let name = settings_name(&self.settings, &address);
        Some(
            Alert::new("removing", format!("Log out of {name}?"))
                .message("Only here in Wayemail: you stay signed in to Google everywhere else, and your mail at Gmail stays as it is. The copy kept on this computer is deleted, and anything not sent yet is lost.")
                .button(AlertButton::new("Cancel", AlertRole::Cancel, move |_, cx| {
                    cancel
                        .update(cx, |this, cx| {
                            this.removing = None;
                            cx.notify();
                        })
                        .ok();
                }))
                .button(AlertButton::new("Log out", AlertRole::Destructive, move |_, cx| {
                    this.update(cx, |this, cx| this.remove_account(&address, cx)).ok();
                })),
        )
    }

    /// Asks before a link that says one address and goes to another is opened.
    pub fn leaving_alert(&self, cx: &mut Context<Self>) -> Option<Alert> {
        let (shown, address) = self.leaving.clone()?;
        let this = cx.entity().downgrade();
        let close = move |cx: &mut App| {
            this.update(cx, |this, cx| {
                this.leaving = None;
                cx.notify();
            })
            .ok();
        };
        let cancel = close.clone();
        let short: String = address.chars().take(300).collect();
        Some(
            Alert::new("leaving", "This link goes somewhere else")
                .message(format!("It says {shown}, and opens {short}"))
                .button(AlertButton::new("Cancel", AlertRole::Cancel, move |_, cx| cancel(cx)))
                .button(AlertButton::new("Open it", AlertRole::Normal, move |_, cx| {
                    close(cx);
                    cx.open_url(&address);
                })),
        )
    }

    /// Whether a message's pictures from the internet are shown without asking.
    pub fn shows_pictures(&self, opened: &crate::window::Opened) -> bool {
        opened.pictures || self.settings.shows_pictures(&opened.header.from_address, opened.known, self.folder() == wayemail_store::Folder::Spam)
    }
}
