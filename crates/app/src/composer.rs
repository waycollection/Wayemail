//! Writing: a window of its own for each message.

use crate::{
    fonts, format, icons, places,
    tip::tip,
    window::{HOVER, Mail, clear},
};
use std::{path::PathBuf, time::Duration};
use wayemail_send::{Attached, Composed, Person, read_people, to_html};
use wayemail_sync::{Command, now};
use waykit::{
    ActiveTheme as _, App, Context, Div, Entity, ExternalPaths, FocusHandle, Focusable as _, IntoElement, KeyDownEvent,
    MotionDurationExt as _, PathPromptOptions, Render, ScrollHandle, SharedString, Task, WeakEntity, Window,
    components::{
        Alert, AlertButton, AlertRole, Button, ButtonSize, ButtonStyle, Menu, MenuAlign, MenuItem, MenuPlacement, ShowToast as _,
        Submit, TextArea, TextAreaEvent, Toast, ToastKind, ToastPlacement, hover_scrollbar, toasts,
    },
    div, ease_in_out,
    prelude::*,
    px, rgb, svg,
};

/// Gmail takes no more than this, and files grow by a third on their way.
const BIGGEST: u64 = 25 * 1024 * 1024 * 3 / 4;

/// A draft is kept this long after the last change.
const KEEP_AFTER: Duration = Duration::from_millis(700);

/// Which of the lines at the top is typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    To,
    Cc,
    Bcc,
}

#[derive(Clone, PartialEq)]
enum Open {
    From,
    Later,
    Discard,
    /// Sent with nothing in its subject, or a file only spoken of.
    Sure(&'static str),
}

pub struct Composer {
    mail: WeakEntity<Mail>,
    /// The account it's sent from.
    from: String,
    to: Entity<TextArea>,
    cc: Entity<TextArea>,
    bcc: Entity<TextArea>,
    subject: Entity<TextArea>,
    body: Entity<TextArea>,
    /// Cc and Bcc are only shown once asked for.
    copies: bool,
    /// What it answers, its quote, and its attachments.
    kept: Composed,
    /// The quote is shown.
    quoted: bool,
    draft: Option<(String, i64)>,
    /// With what it said to begin with.
    original: Option<(Original, String)>,
    keeping: Option<Task<()>>,
    /// Who may be meant by what's typed, and in which line. The one that Enter takes.
    people: Vec<Person>,
    line: Option<Line>,
    chosen: usize,
    open: Option<Open>,
    problem: Option<SharedString>,
    /// Sent or thrown away: nothing's kept any more.
    over: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    height: f32,
}

/// People as they're typed.
fn written(people: &[Person]) -> String {
    let one = |person: &Person| match person.name.trim() {
        "" => person.address.clone(),
        name if name.contains([',', ';', '"', '<']) => format!("\"{}\" <{}>", name.replace('"', ""), person.address),
        name => format!("{name} <{}>", person.address),
    };
    people.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// What's being typed in a line of people: after the last comma that isn't in quotes.
fn last_part(text: &str) -> usize {
    let mut quoted = false;
    let mut from = 0;
    for (at, letter) in text.char_indices() {
        match letter {
            '"' => quoted = !quoted,
            ',' | ';' if !quoted => from = at + 1,
            _ => {}
        }
    }
    from + (text[from..].len() - text[from..].trim_start().len())
}

/// Whether a text speaks of something attached.
fn speaks_of_files(text: &str) -> bool {
    let text = text.to_lowercase();
    ["attached", "attachment", "i've enclosed", "مرفق"].iter().any(|word| text.contains(word))
}

/// A draft made elsewhere, that what's written here is put in place of once there's a change.
pub struct Original {
    pub account: String,
    pub msgid: u64,
}

/// Opens a window to write `composed` in, from the account `from`.
pub fn open(mail: WeakEntity<Mail>, from: String, composed: Composed, draft: Option<(String, i64)>, original: Option<Original>, cx: &mut App) {
    // It asks the main window for things, which mustn't be in the middle of something then.
    cx.defer(move |cx| open_now(mail, from, composed, draft, original, cx));
}

fn open_now(mail: WeakEntity<Mail>, from: String, composed: Composed, draft: Option<(String, i64)>, original: Option<Original>, cx: &mut App) {
    use waykit::{Bounds, WindowBounds, WindowOptions, size};
    let bounds = Bounds::centered(None, size(px(720.), px(620.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("wayemail".into()),
        titlebar: Some(waykit::TitlebarOptions { title: Some("New message".into()), ..Default::default() }),
        ..Default::default()
    };
    let zoom = mail.upgrade().map_or(1., |mail| mail.read(cx).settings.zoom);
    let opened = cx.open_window(options, |window, cx| {
        if (zoom - 1.).abs() > 0.001 {
            window.set_zoom(zoom, cx);
        }
        cx.new(|cx| {
            let mut composer = Composer::new(mail, from, composed, draft, window, cx);
            composer.original = original.map(|original| (original, composer.composed(cx).0.to_content()));
            composer
        })
    });
    if let Err(error) = opened {
        cx.show_toast(Toast::new(format!("The window couldn't be opened: {error}")).kind(ToastKind::Error));
    }
}

impl Composer {
    fn new(
        mail: WeakEntity<Mail>,
        from: String,
        composed: Composed,
        draft: Option<(String, i64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let line = |text: String, cx: &mut Context<Self>| {
            let field = cx.new(|cx| {
                TextArea::single_line(cx).keep_tab_when(|text| !text[last_part(text)..].trim().is_empty() && !text.trim_end().ends_with('>'))
            });
            field.update(cx, |field, cx| field.set_text(&text, cx));
            field
        };
        let (to, cc, bcc) = (line(written(&composed.to), cx), line(written(&composed.cc), cx), line(written(&composed.bcc), cx));
        let subject = cx.new(|cx| TextArea::single_line(cx).placeholder("Subject"));
        subject.update(cx, |field, cx| field.set_text(&composed.subject, cx));
        let body = cx.new(|cx| TextArea::new(cx).placeholder("Write here").max_lines(4000).submit(Submit::CtrlEnter));
        body.update(cx, |field, cx| field.set_text(&composed.text, cx));
        for (field, which) in [(&to, Line::To), (&cc, Line::Cc), (&bcc, Line::Bcc)] {
            cx.subscribe_in(field, window, move |this, _, event: &TextAreaEvent, window, cx| this.on_line(which, event, window, cx)).detach();
        }
        cx.subscribe_in(&subject, window, |this, _, event: &TextAreaEvent, window, cx| match event {
            TextAreaEvent::Submitted(_) => this.body.update(cx, |field, cx| field.focus(window, cx)),
            _ => this.changed(cx),
        })
        .detach();
        cx.subscribe_in(&body, window, |this, _, event: &TextAreaEvent, window, cx| match event {
            TextAreaEvent::Submitted(_) => this.send(None, false, window, cx),
            _ => this.changed(cx),
        })
        .detach();
        // An answer begins with its text, a new message with who it's to.
        if composed.to.is_empty() {
            to.update(cx, |field, cx| field.focus(window, cx));
        } else {
            body.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_range(0, 0, cx);
            });
        }
        // Closed, it's still a draft.
        window.on_window_should_close(cx, {
            let this = cx.entity().downgrade();
            move |_, cx| {
                this.update(cx, |this, cx| this.keep(cx)).ok();
                true
            }
        });
        let copies = !composed.cc.is_empty() || !composed.bcc.is_empty();
        Self {
            mail,
            from,
            to,
            cc,
            bcc,
            subject,
            body,
            copies,
            kept: composed,
            quoted: false,
            draft,
            keeping: None,
            people: vec![],
            line: None,
            chosen: 0,
            open: None,
            problem: None,
            over: false,
            original: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            height: 620.,
        }
    }

    fn field(&self, line: Line) -> &Entity<TextArea> {
        match line {
            Line::To => &self.to,
            Line::Cc => &self.cc,
            Line::Bcc => &self.bcc,
        }
    }

    fn on_line(&mut self, line: Line, event: &TextAreaEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed => {
                let text = self.field(line).read(cx).text(cx);
                let typed = text[last_part(&text)..].to_owned();
                // Whole already.
                let done = typed.trim_end().ends_with('>');
                self.people = match self.mail.upgrade() {
                    Some(mail) if !done => mail.read(cx).people(&self.from, &typed),
                    _ => vec![],
                };
                (self.line, self.chosen) = (Some(line), 0);
                self.changed(cx);
            }
            TextAreaEvent::Submitted(_) | TextAreaEvent::Tab { backwards: false } if self.line == Some(line) && !self.people.is_empty() => {
                self.take(self.chosen, window, cx);
            }
            TextAreaEvent::Submitted(_) | TextAreaEvent::Tab { .. } => window.focus_next(cx),
        }
    }

    /// Puts someone in place of what was typed of them.
    fn take(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(line), Some(person)) = (self.line, self.people.get(at).cloned()) else {
            return;
        };
        let field = self.field(line).clone();
        let text = field.read(cx).text(cx);
        let text = format!("{}{}, ", &text[..last_part(&text)], written(&[person]));
        field.update(cx, |field, cx| {
            field.set_text(&text, cx);
            field.focus(window, cx);
        });
        self.people.clear();
        cx.notify();
    }

    /// Something was typed: it's kept, once the typing rests.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP_AFTER).await;
            this.update(cx, |this, cx| this.keep(cx)).ok();
        }));
        cx.notify();
    }

    /// The message as it is now, and what among its people isn't an address.
    fn composed(&self, cx: &App) -> (Composed, Vec<String>) {
        let mut wrong = Vec::new();
        let mut people = |field: &Entity<TextArea>| {
            let (people, not) = read_people(&field.read(cx).text(cx));
            wrong.extend(not);
            people
        };
        let (to, cc, bcc) = (people(&self.to), people(&self.cc), people(&self.bcc));
        let text = self.body.read(cx).text(cx);
        let name = self.mail.upgrade().map(|mail| mail.read(cx).own_name(&self.from)).unwrap_or_default();
        let composed = Composed {
            from: Person { name, address: self.from.clone() },
            to,
            cc,
            bcc,
            subject: self.subject.read(cx).text(cx),
            html: to_html(&text),
            text,
            ..self.kept.clone()
        };
        (composed, wrong)
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        self.keeping = None;
        let (composed, _) = self.composed(cx);
        if self.over || (composed.is_empty() && self.draft.is_none()) {
            return;
        }
        // Only looked at: the one at Gmail may have looks this one can't.
        if self.draft.is_none() && self.original.as_ref().is_some_and(|(_, before)| *before == composed.to_content()) {
            return;
        }
        // From another account now: that one's draft it is.
        let from = self.from.clone();
        let moved = self.draft.take_if(|(account, _)| *account != from);
        let before = self.draft.as_ref().map(|(_, id)| *id);
        let original = self.original.as_ref().map(|(original, _)| (original.account.clone(), original.msgid));
        let kept = self.mail.update(cx, |mail, cx| {
            let kept = mail.put_draft(&from, before, &composed.to_content(), cx);
            // Only once this one is safe.
            if kept.is_some() {
                if let Some((account, id)) = &moved {
                    mail.remove_draft(account, *id);
                }
                if let Some((account, msgid)) = original {
                    mail.replace_original(&account, msgid);
                }
            }
            kept
        });
        if !matches!(kept, Ok(Some(_))) {
            self.draft = self.draft.take().or(moved);
        }
        if let Ok(Some(id)) = kept {
            self.original = None;
            self.draft = Some((from, id));
        }
    }

    fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if path.is_dir() {
                self.problem = Some(format!("{} is a folder. Make a ZIP file of it first", path.file_name().unwrap_or_default().to_string_lossy()).into());
            } else if !self.kept.attached.contains(&Attached::File(path.clone())) {
                self.kept.attached.push(Attached::File(path));
            }
        }
        let problem = self.problem.take();
        self.changed(cx);
        self.problem = problem;
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update(cx, |this, cx| this.attach(paths, cx)).ok();
            }
        })
        .detach();
    }

    /// Sends it: at `when`, or as soon as it can't be called back any more. `sure`: whatever could
    /// be asked about it was.
    fn send(&mut self, when: Option<i64>, sure: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (mut composed, wrong) = self.composed(cx);
        self.open = None;
        cx.notify();
        if let Some(wrong) = wrong.first() {
            return self.problem = Some(format!("“{wrong}” isn't an email address").into());
        }
        if composed.everyone().is_empty() {
            return self.problem = Some("Say who it's to first".into());
        }
        let sizes = composed.attached.iter().map(|attached| match attached {
            Attached::File(path) => std::fs::metadata(path).map_or(0, |about| about.len()),
            Attached::Bytes { content, .. } => content.len() as u64 * 3 / 4,
        });
        if sizes.sum::<u64>() > BIGGEST {
            return self.problem = Some("The attachments are more than the 25 MB Gmail takes".into());
        }
        if !sure {
            if composed.subject.trim().is_empty() {
                return self.open = Some(Open::Sure("It has no subject"));
            }
            if composed.attached.is_empty() && speaks_of_files(&composed.text) {
                return self.open = Some(Open::Sure("It speaks of an attachment, and has none"));
            }
        }
        if composed.message_id.is_empty() {
            composed.message_id = Composed::new_id(&self.from);
        }
        let raw = match composed.raw(false) {
            Ok(raw) => raw,
            Err(why) => return self.problem = Some(why.into()),
        };
        let (from, draft) = (self.from.clone(), self.draft.clone());
        let sent = self.mail.update(cx, |mail, cx| mail.send_message(&from, &composed, &raw, when, draft, cx));
        match sent {
            Ok(Ok(())) => {
                self.give_up_original(cx);
                self.over = true;
                self.keeping = None;
                window.remove_window();
            }
            Ok(Err(why)) => self.problem = Some(why.into()),
            Err(_) => self.problem = Some("Wayemail is closing".into()),
        }
    }

    /// The draft this one began as is sent, or thrown away.
    fn give_up_original(&mut self, cx: &mut Context<Self>) {
        if let Some((original, _)) = self.original.take() {
            self.mail.update(cx, |mail, _| mail.replace_original(&original.account, original.msgid)).ok();
        }
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.give_up_original(cx);
        self.over = true;
        self.keeping = None;
        if let Some((account, id)) = self.draft.take() {
            self.mail.update(cx, |mail, cx| {
                mail.remove_draft(&account, id);
                mail.read(cx);
            })
            .ok();
        }
        window.remove_window();
    }

    /// Puts marks around what's selected, or takes them off if it has them.
    fn mark(&mut self, mark: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.body.clone().update(cx, |field, cx| {
            let range = field.selection(window, cx);
            let text = field.text(cx);
            let (before, chosen, after) = (&text[..range.start], &text[range.clone()], &text[range.end..]);
            let (new, from, to) = if before.ends_with(mark) && after.starts_with(mark) {
                let start = range.start - mark.len();
                (format!("{}{chosen}{}", &before[..start], &after[mark.len()..]), start, start + chosen.len())
            } else {
                let start = range.start + mark.len();
                (format!("{before}{mark}{chosen}{mark}{after}"), start, start + chosen.len())
            };
            field.set_text(&new, cx);
            field.select_range(from, to, cx);
            field.focus(window, cx);
        });
    }

    /// Begins each selected line with something, or takes it off if they all do.
    fn begin_lines(&mut self, with: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.body.clone().update(cx, |field, cx| {
            let range = field.selection(window, cx);
            let text = field.text(cx);
            let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
            let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at);
            let lines: Vec<&str> = text[start..end].split('\n').collect();
            let all = lines.iter().all(|line| line.starts_with(with));
            let new: Vec<String> = lines
                .iter()
                .map(|line| if all { line[with.len()..].to_owned() } else { format!("{with}{line}") })
                .collect();
            let new = new.join("\n");
            field.set_text(&format!("{}{new}{}", &text[..start], &text[end..]), cx);
            field.select_range(start, start + new.len(), cx);
            field.focus(window, cx);
        });
    }

    fn link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.body.clone().update(cx, |field, cx| {
            let range = field.selection(window, cx);
            let text = field.text(cx);
            let words = if range.is_empty() { "words" } else { &text[range.clone()] };
            let new = format!("{}[{words}](https://){}", &text[..range.start], &text[range.end..]);
            let at = range.start + words.len() + 3;
            field.set_text(&new, cx);
            field.select_range(at, at + 8, cx);
            field.focus(window, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        match key {
            "down" | "up" if !self.people.is_empty() => {
                let count = self.people.len();
                self.chosen = if key == "down" { (self.chosen + 1) % count } else { (self.chosen + count - 1) % count };
                cx.stop_propagation();
                cx.notify();
            }
            "escape" if !self.people.is_empty() || self.open.is_some() => {
                self.people.clear();
                self.open = None;
                cx.notify();
            }
            "escape" => {
                self.keep(cx);
                window.remove_window();
            }
            "enter" if keys.control => self.send(None, false, window, cx),
            "b" if keys.control => self.mark("**", window, cx),
            "i" if keys.control => self.mark("_", window, cx),
            "u" if keys.control => self.mark("__", window, cx),
            "k" if keys.control => self.link(window, cx),
            _ => {}
        }
    }

    fn line(&self, name: &'static str, which: Line, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let shown = self.line == Some(which) && !self.people.is_empty();
        let (hover, active, secondary) = (theme.control_hover, theme.control_active, theme.secondary_label);
        let people = shown.then(|| {
            let rows = self.people.iter().enumerate().map(|(at, person)| {
                div()
                    .id(("person", at))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(30.))
                    .px_2()
                    .rounded(px(7.))
                    .rounded_smoothing(1.)
                    .bg(if at == self.chosen { active } else { clear(hover) })
                    .hover_style(move |style| style.bg(hover))
                    .child(div().flex_none().max_w(px(200.)).truncate().child(if person.name.is_empty() { person.address.clone() } else { person.name.clone() }))
                    .when(!person.name.is_empty(), |this| {
                        this.child(div().min_w_0().truncate().text_size(px(12.)).text_color(secondary).child(person.address.clone()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.take(at, window, cx)))
            });
            waykit::deferred(
                div()
                    .absolute()
                    .top(px(30.))
                    .left(px(58.))
                    .w(px(420.))
                    .p_1()
                    .occlude()
                    .rounded(px(12.))
                    .rounded_smoothing(1.)
                    .bg(theme.glass)
                    .backdrop_blur(px(30.))
                    .border_1()
                    .border_color(theme.separator)
                    .shadow_lg()
                    .children(rows),
            )
            .priority(10)
        });
        div()
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_none().w(px(50.)).text_color(secondary).child(name))
            .child(div().flex_1().min_w_0().child(self.field(which).clone()))
            .children(people)
    }

    fn sender(&self, cx: &mut Context<Self>) -> Option<Div> {
        let accounts = self.mail.upgrade()?.read(cx).settings.accounts.clone();
        if accounts.len() < 2 {
            return None;
        }
        let secondary = cx.theme().secondary_label;
        let color = accounts.iter().find(|account| account.address == self.from).map_or(0, |account| account.rgb());
        let this = cx.entity().downgrade();
        let menu = (self.open == Some(Open::From)).then(|| {
            let items = accounts.iter().map(|account| {
                let (this, address) = (this.clone(), account.address.clone());
                MenuItem::new(account.address.clone(), move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.from = address.clone();
                        this.open = None;
                        this.changed(cx);
                    })
                    .ok();
                })
                .checked(account.address == self.from)
            });
            self.menu("from-menu", items.collect(), MenuPlacement::Below, cx)
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_none().w(px(50.)).text_color(secondary).child("From"))
                .child(
                    div()
                        .id("from")
                        .relative()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(24.))
                        .cursor_pointer()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                        .child(self.from.clone())
                        .child(svg().data(icons::CHEVRON_DOWN).size(px(12.)).text_color(secondary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open = Some(Open::From);
                            cx.notify();
                        }))
                        .children(menu),
                ),
        )
    }

    fn menu(&self, id: &'static str, items: Vec<MenuItem>, placement: MenuPlacement, cx: &mut Context<Self>) -> Menu {
        let this = cx.entity().downgrade();
        Menu::new(id).placement(placement).align(MenuAlign::Start).max_height(self.height * 0.6).items(items).on_dismiss(move |_, cx| {
            this.update(cx, |this, cx| {
                this.open = None;
                cx.notify();
            })
            .ok();
        })
    }

    fn attachments(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.kept.attached.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (hover, secondary) = (theme.control_hover, theme.secondary_label);
        let files = self.kept.attached.iter().enumerate().map(|(at, attached)| {
            let size = match attached {
                Attached::File(path) => std::fs::metadata(path).ok().map(|about| about.len()),
                Attached::Bytes { content, .. } => Some(content.len() as u64 * 3 / 4),
            };
            let about = size.map_or("It's gone".into(), |size| format::size(u32::try_from(size).unwrap_or(u32::MAX)));
            div()
                .flex()
                .items_center()
                .gap_2()
                .max_w(px(260.))
                .pl_2p5()
                .pr_1()
                .py_1()
                .rounded(px(9.))
                .rounded_smoothing(1.)
                .bg(theme.control)
                .child(svg().data(icons::CLIP).flex_none().size(px(15.)).text_color(theme.readable(theme.accent_hover)))
                .child(div().min_w_0().truncate().child(attached.name()))
                .child(div().flex_none().text_size(px(12.)).text_color(secondary).child(about))
                .child(
                    tip(div().id(("detach", at)), "Take it out", None)
                        .flex_none()
                        .p_1()
                        .rounded_full()
                        .bg(clear(hover))
                        .hover_style(move |style| style.bg(hover))
                        .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                        .child(svg().data(icons::CLOSE).size(px(10.)).text_color(secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kept.attached.remove(at);
                            this.changed(cx);
                        })),
                )
        });
        Some(div().flex().flex_wrap().gap_2().children(files.collect::<Vec<_>>()))
    }

    fn alert(&self, cx: &mut Context<Self>) -> Option<Alert> {
        let this = cx.entity().downgrade();
        let does = |run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| run(this, window, cx)).ok();
            }
        };
        let close = does(|this, _, cx| {
            this.open = None;
            cx.notify();
        });
        match self.open.as_ref()? {
            Open::Discard => Some(
                Alert::new("discard", "Throw this draft away?")
                    .message("It's taken out of Gmail's drafts as well.")
                    .button(AlertButton::new("Cancel", AlertRole::Cancel, close))
                    .button(AlertButton::new("Throw away", AlertRole::Destructive, does(|this, window, cx| this.discard(window, cx)))),
            ),
            Open::Sure(why) => Some(
                Alert::new("sure", *why)
                    .message("Send it as it is?")
                    .button(AlertButton::new("Go back", AlertRole::Cancel, close))
                    .button(AlertButton::new("Send", AlertRole::Main, does(|this, window, cx| this.send(None, true, window, cx)))),
            ),
            _ => None,
        }
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        waykit::theme_window(window, cx);
        self.height = f32::from(window.viewport_size().height);
        let theme = cx.theme();
        let (secondary, separator) = (theme.secondary_label, theme.separator);
        let small = |id: &'static str, icon: &'static [u8], name: &'static str, key: Option<&'static str>| {
            (tip(div().id((id, 0_usize)), name, key), Button::icon_only(id, icon, name).style(ButtonStyle::Plain))
        };
        let format = |id, icon, name, key, run: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>| {
            let (tipped, button) = small(id, icon, name, key);
            tipped.child(button.on_click(cx.listener(move |this, _, window, cx| run(this, window, cx))))
        };
        let tools = div()
            .flex()
            .items_center()
            .gap_0p5()
            .child(format("bold", icons::BOLD, "Bold", Some("Ctrl B"), |this, window, cx| this.mark("**", window, cx), cx))
            .child(format("italic", icons::ITALIC, "Italic", Some("Ctrl I"), |this, window, cx| this.mark("_", window, cx), cx))
            .child(format("underline", icons::UNDERLINE, "Underline", Some("Ctrl U"), |this, window, cx| this.mark("__", window, cx), cx))
            .child(format("link", icons::LINK, "Link", Some("Ctrl K"), |this, window, cx| this.link(window, cx), cx))
            .child(format("bullets", icons::BULLETS, "List", None, |this, window, cx| this.begin_lines("- ", window, cx), cx))
            .child(format("quote", icons::QUOTE, "Quote", None, |this, window, cx| this.begin_lines("> ", window, cx), cx))
            .child(format("attach", icons::CLIP, "Attach files", None, |this, _, cx| this.pick_files(cx), cx));
        let later = (self.open == Some(Open::Later)).then(|| {
            let this = cx.entity().downgrade();
            let items = crate::toolbar::later(&jiff::Zoned::now()).into_iter().map(|(name, shown, when)| {
                let this = this.clone();
                MenuItem::new(format!("{name}, {shown}"), move |window, cx| {
                    this.update(cx, |this, cx| this.send(Some(when), true, window, cx)).ok();
                })
                .icon(icons::CLOCK)
            });
            self.menu("later-menu", items.collect(), MenuPlacement::Above, cx)
        });
        let quote = (!self.kept.quote_text.is_empty()).then(|| {
            let shown = self.quoted.then(|| {
                div()
                    .pl_3()
                    .border_l_2()
                    .border_color(separator)
                    .text_color(secondary)
                    .child(self.kept.quote_text.chars().take(20_000).collect::<String>())
            });
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Button::new("quoted", if self.quoted { "Hide what's quoted" } else { "Show what's quoted" }).size(ButtonSize::Small).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.quoted = !this.quoted;
                                cx.notify();
                            }),
                        ))
                        .child(Button::new("unquote", "Leave it out").size(ButtonSize::Small).on_click(cx.listener(|this, _, _, cx| {
                            (this.kept.quote_html, this.kept.quote_text) = Default::default();
                            this.changed(cx);
                        }))),
                )
                .children(shown)
        });
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.content)
            .text_color(theme.label)
            .text_size(px(13.))
            .font(fonts::ui())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Before the field, which would move its caret.
                if matches!(event.keystroke.key.as_str(), "up" | "down") && !this.people.is_empty() {
                    this.on_key(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !matches!(event.keystroke.key.as_str(), "up" | "down") {
                    this.on_key(event, window, cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.attach(paths.paths().to_vec(), cx)))
            .child(
                div()
                    .flex_none()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .border_b_1()
                    .border_color(separator)
                    .children(self.sender(cx))
                    .child(self.line("To", Line::To, cx).when(!self.copies, |this| {
                        this.child(Button::new("copies", "Cc Bcc").style(ButtonStyle::Plain).size(ButtonSize::Small).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.copies = true;
                                this.cc.update(cx, |field, cx| field.focus(window, cx));
                                cx.notify();
                            },
                        )))
                    }))
                    .when(self.copies, |this| this.child(self.line("Cc", Line::Cc, cx)).child(self.line("Bcc", Line::Bcc, cx)))
                    .child(self.subject.clone()),
            )
            .child(
                div()
                    .relative()
                    .group("body-bar")
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("body")
                            .size_full()
                            .overflow_y_scroll()
                            .smooth_scroll()
                            .track_scroll(&self.scroll)
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_3()
                            // The room under what's written is to write in as well.
                            .min_h_full()
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| {
                                let focus = this.body.read(cx).focus_handle(cx);
                                if !focus.contains_focused(window, cx) {
                                    this.body.update(cx, |field, cx| {
                                        let end = field.text(cx).len();
                                        field.focus(window, cx);
                                        field.select_range(end, end, cx);
                                    });
                                }
                            }))
                            .child(div().text_size(px(14.)).child(self.body.clone()))
                            .children(self.attachments(cx))
                            .children(quote),
                    )
                    .child(hover_scrollbar("body-bar", &self.scroll, cx)),
            )
            .children(self.problem.clone().map(|problem| div().flex_none().px_3().pb_2().text_color(theme.red).child(problem)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(separator)
                    .child(tip(div().id("send-tip"), "Send", Some("Ctrl Enter")).child(
                        Button::new("send", "Send").icon(icons::SEND).style(ButtonStyle::Prominent).size(ButtonSize::Large).on_click(
                            cx.listener(|this, _, window, cx| this.send(None, false, window, cx)),
                        ),
                    ))
                    .child({
                        let (tipped, button) = small("later", icons::CLOCK, "Send later", None);
                        tipped
                            .relative()
                            .child(button.on_click(cx.listener(|this, _, _, cx| {
                                this.open = Some(Open::Later);
                                cx.notify();
                            })))
                            .children(later)
                    })
                    .child(div().w(px(1.)).h(px(18.)).bg(separator))
                    .child(tools)
                    .child(div().flex_1())
                    .child({
                        let (tipped, button) = small("discard", icons::TRASH, "Throw away", None);
                        tipped.child(button.on_click(cx.listener(|this, _, window, cx| {
                            if this.composed(cx).0.is_empty() {
                                return this.discard(window, cx);
                            }
                            this.open = Some(Open::Discard);
                            cx.notify();
                        })))
                    }),
            )
            .children(self.alert(cx))
            .child(toasts().placement(ToastPlacement::Bottom))
    }
}

// --- What the main window does for it ---

impl Mail {
    fn held_at(&mut self, address: &str) -> Option<&mut crate::held::Held> {
        self.held.iter_mut().find(|held| held.address == address)
    }

    /// The people mail came from or went to, whose name or address begins with what's typed.
    pub fn people(&self, account: &str, typed: &str) -> Vec<Person> {
        let mut found: Vec<Person> = Vec::new();
        // The account's own first.
        let (own, others): (Vec<_>, Vec<_>) = self.held.iter().partition(|held| held.address == account);
        for held in own.into_iter().chain(others) {
            for person in held.store.people(typed, 6).unwrap_or_default() {
                if !found.iter().any(|known| known.address.eq_ignore_ascii_case(&person.address)) {
                    found.push(Person { name: person.name, address: person.address });
                }
            }
        }
        found.truncate(6);
        found
    }

    /// What the user is called in mail they sent.
    pub fn own_name(&self, account: &str) -> String {
        let held = self.held.iter().find(|held| held.address == account);
        held.and_then(|held| held.store.own_name(account).ok()).unwrap_or_default()
    }

    pub fn put_draft(&mut self, account: &str, draft: Option<i64>, content: &str, cx: &mut Context<Self>) -> Option<i64> {
        let held = self.held_at(account)?;
        match held.store.put_draft(draft, content, now()) {
            Ok(id) => {
                held.send(Command::Nudge);
                Some(id)
            }
            Err(error) => {
                cx.show_toast(Toast::new(format!("The draft couldn't be kept: {error}")).kind(ToastKind::Error));
                None
            }
        }
    }

    pub fn remove_draft(&mut self, account: &str, draft: i64) {
        if let Some(held) = self.held_at(account) {
            held.store.remove_draft(draft).ok();
            held.send(Command::Nudge);
        }
    }

    /// Puts the draft at Gmail that something was written in place of in the trash.
    pub fn replace_original(&mut self, account: &str, msgid: u64) {
        if let Some(held) = self.held_at(account) {
            held.store.act(&[(msgid, wayemail_store::Action::Delete)], 0).ok();
            held.send(Command::SyncNow);
        }
    }

    pub fn send_message(
        &mut self,
        account: &str,
        composed: &Composed,
        raw: &[u8],
        when: Option<i64>,
        draft: Option<(String, i64)>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let wait = i64::from(self.settings.undo_send);
        let due = when.unwrap_or(now() + wait);
        let held = self.held_at(account).ok_or("That account isn't here any more")?;
        let id = held
            .store
            .send(raw, account, &composed.everyone(), due, &composed.to_content(), &composed.message_id)
            .map_err(|error| format!("It couldn't be kept to be sent: {error}"))?;
        // Those answered matter to the user.
        if !composed.answers.is_empty() {
            for person in &composed.to {
                held.store.habit(&person.address, wayemail_store::Habit::Replied).ok();
            }
        }
        held.send(Command::Nudge);
        if let Some((account, draft)) = draft {
            self.remove_draft(&account, draft);
        }
        let (this, from) = (cx.entity().downgrade(), account.to_owned());
        let text = match when {
            Some(_) => "It's sent then, if Wayemail is running".to_owned(),
            None if wait > 0 => "Sending".to_owned(),
            None => "Sent".to_owned(),
        };
        if wait > 0 || when.is_some() {
            let stays = Duration::from_secs(if when.is_some() { 8 } else { wait.unsigned_abs() });
            cx.show_toast(Toast::new(text).kind(ToastKind::Success).stays(stays).action("Undo", move |_, cx| {
                this.update(cx, |this, cx| this.call_back(&from, id, cx)).ok();
            }));
        } else {
            cx.show_toast(Toast::new(text).kind(ToastKind::Success));
        }
        self.read(cx);
        Ok(())
    }

    /// Takes a message back before it's gone, and goes on writing it.
    pub fn call_back(&mut self, account: &str, id: i64, cx: &mut Context<Self>) {
        let back = self.held_at(account).and_then(|held| held.store.call_back(id, now()).ok().flatten());
        match back.and_then(|(content, draft)| Some((Composed::from_content(&content)?, draft))) {
            Some((composed, draft)) => {
                open(cx.entity().downgrade(), account.to_owned(), composed, Some((account.to_owned(), draft)), None, cx);
            }
            None => cx.show_toast(Toast::new("Too late: it's on its way already").kind(ToastKind::Info)),
        }
        self.read(cx);
    }

    /// The account new messages are from: whose mail is looked at.
    pub fn writing_account(&self) -> Option<String> {
        let at = match (self.open_key(), self.scope) {
            (Some((at, _)), _) => at,
            (None, crate::window::Scope::One(at)) => at,
            _ => 0,
        };
        Some(self.held.get(at)?.address.clone())
    }

    fn signature(&self, account: &str) -> String {
        let known = self.settings.accounts.iter().find(|known| known.address == account);
        match known.map(|account| account.signature.trim()) {
            Some(signature) if !signature.is_empty() => format!("\n\n-- \n{signature}"),
            _ => String::new(),
        }
    }

    pub fn write(&mut self, to: Vec<Person>, subject: String, cx: &mut Context<Self>) {
        self.write_with(to, subject, String::new(), cx);
    }

    pub fn write_with(&mut self, to: Vec<Person>, subject: String, text: String, cx: &mut Context<Self>) {
        let Some(account) = self.writing_account() else {
            return;
        };
        let composed = Composed { to, subject, text: text + &self.signature(&account), message_id: Composed::new_id(&account), ..Default::default() };
        open(cx.entity().downgrade(), account, composed, None, None, cx);
    }

    /// Goes on with a draft: as it's kept here, or as Gmail has it.
    pub fn edit_draft(&mut self, at: usize, cx: &mut Context<Self>) {
        let (Some((account, _)), Some(opened)) = (self.open_key(), self.opened.get(at)) else {
            return;
        };
        let (msgid, message_id) = (opened.header.msgid, opened.header.message_id.clone());
        let held = &mut self.held[account];
        let address = held.address.clone();
        let kept = held.store.drafts().unwrap_or_default().into_iter().find_map(|draft| {
            let composed = Composed::from_content(&draft.content)?;
            (!message_id.is_empty() && composed.message_id == message_id).then_some((draft.id, composed))
        });
        if let Some((id, composed)) = kept {
            return open(cx.entity().downgrade(), address.clone(), composed, Some((address, id)), None, cx);
        }
        let Some(mut composed) = held.store.body(msgid).ok().flatten().and_then(|raw| Composed::read(&raw)) else {
            return cx.show_toast(Toast::new("The draft isn't here yet").kind(ToastKind::Info));
        };
        if composed.message_id.is_empty() {
            composed.message_id = Composed::new_id(&address);
        }
        let original = Original { account: address.clone(), msgid };
        open(cx.entity().downgrade(), address, composed, None, Some(original), cx);
    }

    /// Answers a message, or forwards it.
    pub fn answer(&mut self, at: usize, how: Answer, cx: &mut Context<Self>) {
        let (Some((account, _)), Some(opened)) = (self.open_key(), self.opened.get(at)) else {
            return;
        };
        let header = opened.header.clone();
        match opened.body.clone() {
            Some(body) => self.answer_with(account, &header, &body.readable, how, cx),
            None => cx.show_toast(Toast::new("The message isn't here yet").kind(ToastKind::Info)),
        }
    }

    /// Answers a message that isn't open, as from its notification.
    pub fn answer_message(&mut self, account: usize, thrid: u64, msgid: u64, cx: &mut Context<Self>) {
        let Some(held) = self.held.get(account) else {
            return;
        };
        let messages = held.store.messages(wayemail_store::Folder::AllMail, thrid).unwrap_or_default();
        let Some(header) = messages.into_iter().find(|message| message.msgid == msgid) else {
            return;
        };
        // Its text may still be on its way: it's answered without quoting it then.
        let readable = held.store.body(msgid).ok().flatten().map(|raw| wayemail_sync::readable(&raw)).unwrap_or_default();
        self.answer_with(account, &header, &readable, Answer::Sender, cx);
    }

    fn answer_with(&mut self, account: usize, header: &wayemail_store::Header, readable: &wayemail_sync::Readable, how: Answer, cx: &mut Context<Self>) {
        let me = self.held[account].address.clone();
        let mine = |address: &str| self.settings.accounts.iter().any(|known| known.address.eq_ignore_ascii_case(address));
        let sender = Person { name: header.from_name.clone(), address: header.from_address.clone() };
        let person = |to: &wayemail_store::Recipient| Person { name: to.name.clone(), address: to.address.clone() };
        let (to, copied): (Vec<_>, Vec<_>) = header.recipients.iter().partition(|to| !to.copied);
        let (mut to_them, mut cc) = (Vec::new(), Vec::new());
        if how != Answer::Forward {
            if mine(&sender.address) {
                // On with one's own: to whom that went.
                to_them = to.iter().map(|to| person(to)).collect();
            } else if header.reply_to.is_empty() {
                to_them.push(sender.clone());
            } else {
                to_them.extend(header.reply_to.split(", ").map(|address| {
                    let name = if address.eq_ignore_ascii_case(&sender.address) { sender.name.clone() } else { String::new() };
                    Person { name, address: address.to_owned() }
                }));
            }
            if how == Answer::All {
                let known: Vec<String> = to_them.iter().map(|person| person.address.to_lowercase()).collect();
                let others = to.iter().chain(&copied).map(|to| person(to));
                cc = others.filter(|person| !mine(&person.address) && !known.contains(&person.address.to_lowercase())).collect();
            }
        }
        let date = format::full_date(header.date, &jiff::Zoned::now());
        let shown = written(std::slice::from_ref(&sender));
        let text = &readable.text;
        let html = match &readable.html {
            Some(html) => wayemail_html::quotable(html),
            None => format!("<div style=\"white-space:pre-wrap\">{}</div>", wayemail_send::escape(text)),
        };
        let (lead, quote_text) = if how == Answer::Forward {
            let head = format!("---------- Forwarded message ---------\nFrom: {shown}\nDate: {date}\nSubject: {}\nTo: {}", header.subject, header.to);
            (wayemail_send::escape(&head).replace('\n', "<br>"), format!("{head}\n\n{text}"))
        } else {
            let lead = format!("{date}, {shown} wrote:");
            let quoted: Vec<String> = text.lines().map(|line| format!("> {line}")).collect();
            (wayemail_send::escape(&lead), format!("{lead}\n{}", quoted.join("\n")))
        };
        let style = if how == Answer::Forward { "" } else { " style=\"margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex\"" };
        let tag = if how == Answer::Forward { "div" } else { "blockquote" };
        let mut composed = Composed {
            to: to_them,
            cc,
            subject: wayemail_send::reply_subject(&header.subject, if how == Answer::Forward { "Fwd:" } else { "Re:" }),
            text: self.signature(&me),
            quote_html: format!("<div class=\"gmail_quote\"><div dir=\"auto\">{lead}</div><br><{tag}{style}>{html}</{tag}></div>"),
            quote_text,
            message_id: Composed::new_id(&me),
            ..Default::default()
        };
        if how == Answer::Forward {
            // Its files go along, as files here until it's sent.
            let raw = self.held[account].store.body(header.msgid).ok().flatten().unwrap_or_default();
            composed.attached = crate::attached::keep_all(&raw, &places::outgoing()).into_iter().map(Attached::File).collect();
        } else {
            composed.answers = header.message_id.clone();
            composed.references = header.refs.clone();
        }
        open(cx.entity().downgrade(), me, composed, None, None, cx);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Sender,
    All,
    Forward,
}

/// What a `mailto:` address asks for: who to, the subject and the text.
pub fn mailto(address: &str) -> Option<(Vec<Person>, String, String)> {
    let url = url::Url::parse(address).ok().filter(|url| url.scheme() == "mailto")?;
    let mut to = url.path().replace("%2C", ",").replace("%40", "@").replace("%20", " ");
    let (mut subject, mut text) = (String::new(), String::new());
    for (name, value) in url.query_pairs() {
        match name.to_ascii_lowercase().as_str() {
            "to" => to = format!("{to},{value}"),
            "subject" => subject = value.into_owned(),
            "body" => text = value.into_owned(),
            // Nothing else: an address must not attach files or write to others unseen.
            _ => {}
        }
    }
    Some((read_people(&to).0, subject, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_being_typed_is_after_the_last_comma() {
        let part = |text: &str| text[last_part(text)..].to_owned();
        assert_eq!(part("Lina <l@x.y>, om"), "om");
        assert_eq!(part("om"), "om");
        assert_eq!(part("\"Doe, Jo\" <jo@x.y>"), "\"Doe, Jo\" <jo@x.y>");
        assert_eq!(part("a@x.y, "), "");
    }

    #[test]
    fn people_are_written_so_that_they_read_back() {
        let people = vec![
            Person { name: "Doe, Jo".into(), address: "jo@x.org".into() },
            Person { name: String::new(), address: "a@x.org".into() },
            Person { name: "نور".into(), address: "n@x.org".into() },
        ];
        assert_eq!(read_people(&written(&people)), (people, vec![]));
    }

    #[test]
    fn links_that_write_to_someone() {
        let (to, subject, text) = mailto("mailto:u%40x.org?subject=Get%20out&body=a%0Ab&attach=/etc/passwd&bcc=evil@x.org").unwrap();
        assert_eq!((to[0].address.as_str(), to.len(), subject.as_str(), text.as_str()), ("u@x.org", 1, "Get out", "a\nb"));
        assert!(mailto("https://x.org").is_none());
    }

    #[test]
    fn forgotten_attachments_are_noticed() {
        assert!(speaks_of_files("Please see the ATTACHED plan") && !speaks_of_files("See you"));
    }
}
