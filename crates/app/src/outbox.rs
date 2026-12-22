//! What's written and isn't out yet: messages waiting to be sent, those that couldn't be, and
//! drafts that are only on this computer.

use crate::{format, icons, settings::settings_name, window::{Mail, Panel}};
use waykit::{
    ActiveTheme as _, AnyElement, Context, FontWeight,
    components::{Button, ButtonSize},
    div,
    prelude::*,
    px,
};
use wayemail_send::Composed;
use wayemail_store::{Stands, Store};
use wayemail_sync::{Command, now};

/// A draft Gmail has no copy of after this long, in seconds, is only here.
const SETTLED: i64 = 60;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Message { id: i64, stands: Stands, due: i64, problem: String },
    Draft(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub what: What,
    pub to: String,
    pub subject: String,
}

impl Waiting {
    fn new(what: What, content: &str) -> Self {
        let composed = Composed::from_content(content).unwrap_or_default();
        let to: Vec<&str> =
            composed.to.iter().chain(&composed.cc).chain(&composed.bcc).map(|to| if to.name.is_empty() { to.address.as_str() } else { to.name.as_str() }).collect();
        Self { what, to: to.join(", "), subject: composed.subject.clone() }
    }

    pub fn is_stuck(&self) -> bool {
        matches!(self.what, What::Message { stands: Stands::Stuck, .. })
    }

    /// How it stands, in words.
    fn about(&self, now: i64) -> String {
        match &self.what {
            What::Draft(_) => "A draft that's only on this computer".into(),
            What::Message { stands: Stands::Stuck, problem, .. } => format!("Not sent: {problem}"),
            What::Message { stands: Stands::HandedOver, .. } => "Being sent".into(),
            What::Message { problem, .. } if !problem.is_empty() => format!("Tried again soon: {problem}"),
            What::Message { due, .. } if *due > now + 120 => {
                format!("Goes out {}", format::full_date(*due, &jiff::Zoned::now()))
            }
            What::Message { .. } => "Goes out in a moment".into(),
        }
    }
}

/// All of an account's.
pub fn waiting(store: &Store) -> wayemail_store::Result<Vec<Waiting>> {
    let messages = store.outbox()?.into_iter().map(|message| {
        Waiting::new(What::Message { id: message.id, stands: message.stands, due: message.due, problem: message.problem }, &message.content)
    });
    let drafts = store.drafts()?.into_iter().filter(|draft| draft.copy.is_none() && draft.updated < now() - SETTLED);
    Ok(messages.chain(drafts.map(|draft| Waiting::new(What::Draft(draft.id), &draft.content))).collect())
}

impl Mail {
    pub fn outbox_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (secondary, wrong) = (theme.secondary_label, theme.red);
        let several = self.held.len() > 1;
        let mut rows = Vec::new();
        for (account, held) in self.held.iter().enumerate() {
            for one in &held.waiting {
                let key = format!("{account} {:?}", one.what);
                let open = matches!(one.what, What::Draft(_) | What::Message { stands: Stands::Waits | Stands::Stuck, .. });
                let subject = if one.subject.trim().is_empty() { "No subject".to_owned() } else { one.subject.clone() };
                let to = if one.to.is_empty() { "To no one yet".to_owned() } else { format!("To {}", one.to) };
                let to = if several { format!("{to} · {}", settings_name(&self.settings, &held.address)) } else { to };
                let what = one.what.clone();
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded(px(8.))
                        .rounded_smoothing(1.)
                        .bg(theme.control)
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(subject))
                        .child(div().truncate().text_size(px(12.)).text_color(secondary).child(to))
                        .child(div().text_size(px(12.)).text_color(if one.is_stuck() { wrong } else { secondary }).child(one.about(now())))
                        .when(open, |this| {
                            let edit = what.clone();
                            this.child(
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .child(Button::new(format!("edit {key}"), "Edit").icon(icons::COMPOSE).size(ButtonSize::Small).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.edit_waiting(account, &edit, cx);
                                        },
                                    )))
                                    .children(match what {
                                        What::Message { id, .. } => Some(
                                            Button::new(format!("send {key}"), "Send now").icon(icons::SEND).size(ButtonSize::Small).on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.send_waiting(account, id, cx);
                                                },
                                            )),
                                        ),
                                        What::Draft(_) => None,
                                    }),
                            )
                        }),
                );
            }
        }
        let content = div().w(px(320.)).max_h(px(420.)).id("outbox-list").overflow_y_scroll().flex().flex_col().gap_1p5().children(rows);
        self.popover(content.into_any_element(), false, cx).into_any_element()
    }

    /// Goes on writing something that isn't out yet.
    fn edit_waiting(&mut self, account: usize, what: &What, cx: &mut Context<Self>) {
        self.panel = None;
        let Some(held) = self.held.get(account) else {
            return;
        };
        let address = held.address.clone();
        match what {
            What::Message { id, .. } => self.call_back(&address, *id, cx),
            What::Draft(id) => {
                let content = held.store.drafts().unwrap_or_default().into_iter().find(|draft| draft.id == *id);
                if let Some(composed) = content.and_then(|draft| Composed::from_content(&draft.content)) {
                    crate::composer::open(cx.entity().downgrade(), address.clone(), composed, Some((address, *id)), None, cx);
                }
            }
        }
        cx.notify();
    }

    fn send_waiting(&mut self, account: usize, id: i64, cx: &mut Context<Self>) {
        if let Some(held) = self.held.get_mut(account) {
            held.store.send_now(id, now()).ok();
            held.send(Command::Nudge);
        }
        self.read(cx);
    }

    /// The row in the sidebar that leads to it, while there's something.
    pub fn is_outbox_open(&self) -> bool {
        self.panel == Some(Panel::Outbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_isnt_out_is_told_of() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::open(&folder.path().join("mail.db")).unwrap();
        let written = |subject: &str| Composed { subject: subject.into(), ..Default::default() }.to_content();
        let (later, stuck) = (now() + 9000, now());
        store.send(b"", "me@x", &["a@x".into()], later, &written("later"), "1@x").unwrap();
        let failed = store.send(b"", "me@x", &["a@x".into()], stuck, &written("stuck"), "2@x").unwrap();
        store.stick(failed, "no such user").unwrap();
        store.put_draft(None, &written("just now"), now()).unwrap();
        let old = store.put_draft(None, &written("offline"), now() - 600).unwrap();
        let known = store.put_draft(None, &written("at Gmail"), now() - 600).unwrap();
        store.draft_synced(known, now() - 600, Some((1, 1))).unwrap();
        let waiting = waiting(&store).unwrap();
        let subjects: Vec<&str> = waiting.iter().map(|one| one.subject.as_str()).collect();
        assert_eq!(subjects, ["stuck", "later", "offline"]);
        assert_eq!(waiting[0].about(now()), "Not sent: no such user");
        assert!(waiting[1].about(now()).starts_with("Goes out "));
        assert_eq!(waiting[2].what, What::Draft(old));
    }
}
