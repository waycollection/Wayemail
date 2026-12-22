//! The window: what it knows, what it does, and how its parts are arranged.

use crate::{
    fonts, icons, places,
    settings::{Layout, Settings},
    thread::{self, Verb},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use wayemail_auth::{Account, AuthError, ClientFile};
use wayemail_store::{Header, Sort, Store, ThreadRow, View};
use wayemail_sync::{Command, Event, Readable, Worker, readable};
use waykit::{
    ActiveTheme as _, Anchor, App, Context, FocusHandle, IntoElement, KeyDownEvent, Pixels, Point, Render,
    ScrollHandle, ScrollStrategy, SharedString, UniformListScrollHandle, Window, anchored,
    components::{
        Button, ButtonSize, ButtonStyle, Menu, MenuAlign, MenuItem, MenuPlacement, SegmentedControl, ShowToast as _,
        Spinner, Toast, ToastKind, ToastPlacement, toasts,
    },
    deferred, div, point,
    prelude::*,
    px, svg,
};

/// How long hovering takes to show, as everywhere in waykit's apps.
pub const HOVER: Duration = Duration::from_millis(64);

/// How often the sync is listened to.
const LISTEN_EVERY: Duration = Duration::from_millis(100);

/// What stands between the user and their mail, if anything.
#[derive(Clone)]
pub enum Stage {
    NoClientFile,
    SignedOut { why: Option<SharedString> },
    SigningIn { cancel: Arc<AtomicBool> },
    Mail,
}

/// How the sync is doing.
#[derive(Clone, PartialEq)]
pub enum Health {
    Good,
    First { done: u32, total: u32 },
    Offline,
    SignInAgain,
    NoKeyring,
    Problem(SharedString),
}

/// A message of the open thread.
#[derive(Clone)]
pub struct Opened {
    pub header: Header,
    /// Nothing while it's on its way.
    pub body: Option<Arc<Readable>>,
    /// Google couldn't give it.
    pub lacks_body: bool,
    pub unfolded: bool,
    /// A very long text shown whole.
    pub whole: bool,
}

/// What's read of the store in the background, all at once.
struct Read {
    threads: Vec<u64>,
    unread: HashMap<View, u32>,
    labels: Vec<String>,
    opened: Option<Vec<ReadMessage>>,
}

/// A message, its body if it's here, and whether it couldn't be had.
type ReadMessage = (Header, Option<Arc<Readable>>, bool);

pub struct Mail {
    pub settings: Settings,
    pub stage: Stage,
    pub health: Health,
    /// The mail kept here couldn't be read, the last time it was tried.
    unreadable: Option<SharedString>,
    client: Option<ClientFile>,
    /// For what's drawn and done.
    pub store: Option<Store>,
    /// A second connection, for what takes longer: that's read in the background.
    reader: Option<Arc<Mutex<Store>>>,
    worker: Option<Worker>,
    pub view: View,
    pub sort: Sort,
    pub threads: Vec<u64>,
    pub rows: HashMap<u64, ThreadRow>,
    pub unread: HashMap<View, u32>,
    pub labels: Vec<String>,
    /// The first list was read: an empty one really is empty.
    pub listed: bool,
    pub selected: Option<u64>,
    pub opened: Vec<Opened>,
    reading: bool,
    read_again: bool,
    /// The thread was just opened: it's marked read once it's here.
    mark_read: bool,
    settings_open: bool,
    menu: Option<(Point<Pixels>, u64)>,
    pub focus: FocusHandle,
    pub list_scroll: UniformListScrollHandle,
    pub sidebar_scroll: ScrollHandle,
    pub reading_scroll: ScrollHandle,
    pub width: f32,
    pub height: f32,
}

impl Mail {
    pub fn new(demo: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            settings: Settings::read(&places::settings()),
            stage: Stage::SignedOut { why: None },
            health: Health::Good,
            unreadable: None,
            client: None,
            store: None,
            reader: None,
            worker: None,
            view: View::Inbox,
            sort: Sort::default(),
            threads: Vec::new(),
            rows: HashMap::new(),
            unread: HashMap::new(),
            labels: Vec::new(),
            listed: false,
            selected: None,
            opened: Vec::new(),
            reading: false,
            read_again: false,
            mark_read: false,
            settings_open: false,
            menu: None,
            focus,
            list_scroll: UniformListScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            reading_scroll: ScrollHandle::new(),
            width: 1280.,
            height: 800.,
        };
        if let Some(file) = demo {
            this.settings.account = Some("me@example.com".into());
            this.open_store(file, cx);
            #[cfg(debug_assertions)]
            this.show_for_picture();
        } else {
            this.begin(cx);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LISTEN_EVERY).await;
                if this.update(cx, |this, cx| this.listen(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        this
    }

    /// For pictures of the demo: opens what `WAYEMAIL_SHOW` names.
    #[cfg(debug_assertions)]
    fn show_for_picture(&mut self) {
        let show = std::env::var("WAYEMAIL_SHOW").unwrap_or_default();
        for what in show.split(',') {
            match what {
                "thread" => self.selected = Some(1),
                "settings" => self.settings_open = true,
                "menu" => self.menu = Some((point(px(320.), px(200.)), 2)),
                "progress" => self.health = Health::First { done: 4653, total: 10855 },
                "offline" => self.health = Health::Offline,
                "again" => self.health = Health::SignInAgain,
                "empty" => self.view = View::Drafts,
                "welcome" => self.stage = Stage::SignedOut { why: Some("Wayemail wasn't allowed to use your Gmail".into()) },
                "no-file" => self.stage = Stage::NoClientFile,
                _ => {}
            }
        }
    }

    /// Looks for what's needed to start, and starts if it's all there.
    pub fn begin(&mut self, cx: &mut Context<Self>) {
        match ClientFile::read(&places::client_file()) {
            Ok(client) => self.client = Some(client),
            Err(AuthError::NoClientFile) => {
                self.stage = Stage::NoClientFile;
                return cx.notify();
            }
            Err(error) => {
                self.stage = Stage::SignedOut { why: Some(error.to_string().into()) };
                return cx.notify();
            }
        }
        if let Some(address) = self.settings.account.clone() {
            self.start(Account { address }, cx);
        } else {
            self.stage = Stage::SignedOut { why: None };
            cx.notify();
        }
    }

    fn start(&mut self, account: Account, cx: &mut Context<Self>) {
        let file = match places::mail(&account.address) {
            Ok(file) => file,
            Err(error) => {
                self.stage = Stage::SignedOut { why: Some(format!("There's nowhere to keep mail: {error}").into()) };
                return cx.notify();
            }
        };
        self.open_store(file.clone(), cx);
        if let (Stage::Mail, Some(client)) = (&self.stage, self.client.clone()) {
            self.worker = Some(wayemail_sync::start(client, account, file));
        }
    }

    fn open_store(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        match Store::open(&file).and_then(|store| Ok((store, Store::open(&file)?))) {
            Ok((store, reader)) => {
                self.store = Some(store);
                self.reader = Some(Arc::new(Mutex::new(reader)));
                self.stage = Stage::Mail;
                self.health = Health::Good;
                (self.threads, self.selected, self.opened, self.listed) = Default::default();
                self.read(cx);
            }
            Err(error) => {
                self.stage = Stage::SignedOut { why: Some(format!("The mail kept here can't be opened: {error}").into()) };
            }
        }
        cx.notify();
    }

    /// Signs in, with `only` this account if it's one that was signed in before.
    pub fn sign_in(&mut self, only: Option<Account>, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return self.begin(cx);
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.stage = Stage::SigningIn { cancel: cancel.clone() };
        let (show, shown) = std::sync::mpsc::channel::<String>();
        // Waiting for the browser takes minutes: a thread of its own, not one of the shared ones.
        let (answer, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = wayemail_auth::sign_in(&client, only.as_ref(), &cancel, |url| {
                show.send(url.to_owned()).ok();
            })
            .and_then(|(account, token)| wayemail_auth::save(&account, &token).map(|()| account));
            answer.send(result).ok();
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LISTEN_EVERY).await;
                let done = this.update(cx, |this, cx| {
                    if let Ok(url) = shown.try_recv() {
                        cx.open_url(&url);
                    }
                    let Ok(result) = answered.try_recv() else {
                        return false;
                    };
                    match result {
                        Ok(account) => {
                            this.settings.account = Some(account.address.clone());
                            this.save_settings(cx);
                            this.start(account, cx);
                        }
                        Err(error) => {
                            let why = (error != AuthError::Cancelled).then(|| error.to_string().into());
                            // Asked to sign in again and didn't: the mail kept here is still here.
                            if this.store.is_some() {
                                this.stage = Stage::Mail;
                                if let Some(why) = why {
                                    cx.show_toast(Toast::new(why).kind(ToastKind::Error));
                                }
                            } else {
                                this.stage = Stage::SignedOut { why };
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Stage::SigningIn { cancel } = &self.stage {
            cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    fn save_settings(&self, cx: &mut Context<Self>) {
        if let Err(error) = self.settings.save(&places::settings()) {
            cx.show_toast(Toast::new(format!("Settings couldn't be saved: {error}")).kind(ToastKind::Error));
        }
    }

    /// Hears what the sync has to say.
    fn listen(&mut self, cx: &mut Context<Self>) {
        let Some(worker) = &self.worker else {
            return;
        };
        let events: Vec<Event> = worker.events.try_iter().collect();
        if events.is_empty() {
            return;
        }
        let mut changed = false;
        for event in events {
            match event {
                Event::Changed => changed = true,
                Event::Progress { done, total } => self.health = Health::First { done, total },
                Event::Offline => self.health = Health::Offline,
                Event::UpToDate => self.health = Health::Good,
                Event::SignInAgain => self.health = Health::SignInAgain,
                Event::NoKeyring => self.health = Health::NoKeyring,
                Event::Problem(what) => self.health = Health::Problem(what.into()),
                Event::ActionRefused { why, .. } => {
                    cx.show_toast(Toast::new(format!("Gmail didn't do that: {why}")).kind(ToastKind::Warning));
                }
            }
        }
        if changed {
            self.read(cx);
        }
        cx.notify();
    }

    fn send(&self, command: Command) {
        if let Some(worker) = &self.worker {
            worker.commands.send(command).ok();
        }
    }

    /// Reads the list, the counts and the open thread again, in the background. Asked for again
    /// meanwhile, it's done once more after that.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            self.read_again = true;
            return;
        }
        let Some(reader) = self.reader.clone() else {
            return;
        };
        self.reading = true;
        let (view, sort, selected) = (self.view.clone(), self.effective_sort(), self.selected);
        let asked = (view.clone(), sort, selected);
        let kept: HashMap<u64, Arc<Readable>> = self
            .opened
            .iter()
            .filter_map(|opened| Some((opened.header.msgid, opened.body.clone()?)))
            .collect();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let store = reader.lock().unwrap_or_else(PoisonError::into_inner);
                    read_store(&store, &view, sort, selected, &kept)
                })
                .await;
            this.update(cx, |this, cx| {
                this.reading = false;
                let current = asked == (this.view.clone(), this.effective_sort(), this.selected);
                this.unreadable = None;
                match read {
                    Ok(read) if current => this.show(read, cx),
                    Ok(_) => this.read_again = true,
                    Err(error) => {
                        this.unreadable = Some(format!("The mail kept here can't be read: {error}").into());
                    }
                }
                if std::mem::take(&mut this.read_again) {
                    this.read(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show(&mut self, read: Read, cx: &mut Context<Self>) {
        self.threads = read.threads;
        self.unread = read.unread;
        self.labels = read.labels;
        self.listed = true;
        self.rows.clear();
        let Some(messages) = read.opened else {
            return;
        };
        if messages.is_empty() {
            // Gone at Google meanwhile.
            self.selected = None;
            self.opened.clear();
            return;
        }
        let first_unread = messages.iter().position(|(header, ..)| !header.seen);
        let newest = messages.len() - 1;
        let before = std::mem::take(&mut self.opened);
        self.opened = messages
            .into_iter()
            .enumerate()
            .map(|(at, (header, body, lacks_body))| {
                let known = before.iter().find(|opened| opened.header.msgid == header.msgid);
                Opened {
                    // Newest open, and what wasn't read yet.
                    unfolded: known.map_or_else(
                        || at == newest || first_unread.is_some_and(|first| at >= first),
                        |known| known.unfolded,
                    ),
                    whole: known.is_some_and(|known| known.whole),
                    header,
                    body,
                    lacks_body,
                }
            })
            .collect();
        for opened in &self.opened {
            let asked = before.iter().any(|known| known.header.msgid == opened.header.msgid);
            if opened.unfolded && opened.body.is_none() && !asked {
                self.send(Command::Fetch(opened.header.msgid));
            }
        }
        if std::mem::take(&mut self.mark_read) {
            self.act(Verb::Read, cx);
        }
    }

    /// Only the layout with columns can be sorted by them.
    fn effective_sort(&self) -> Sort {
        if self.settings.layout == Layout::ReadingBelow { self.sort } else { Sort::default() }
    }

    /// The row of a thread, read when it's about to be drawn.
    pub fn row(&mut self, thrid: u64) -> Option<ThreadRow> {
        if !self.rows.contains_key(&thrid) {
            let row = self.store.as_ref()?.rows(&[thrid]).ok()?.pop()?;
            self.rows.insert(thrid, row);
        }
        self.rows.get(&thrid).cloned()
    }

    pub fn go(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.threads.clear();
            self.listed = false;
            self.close(cx);
            self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.read(cx);
        cx.notify();
    }

    pub fn open(&mut self, thrid: u64, cx: &mut Context<Self>) {
        if self.selected != Some(thrid) {
            self.opened.clear();
            self.reading_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.selected = Some(thrid);
        self.mark_read = true;
        if let Some(at) = self.threads.iter().position(|thread| *thread == thrid) {
            self.list_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
        self.read(cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.mark_read = false;
        self.opened.clear();
        cx.notify();
    }

    pub fn unfold(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(opened) = self.opened.get_mut(at) {
            opened.unfolded = !opened.unfolded;
            if opened.unfolded && opened.body.is_none() {
                let msgid = opened.header.msgid;
                self.send(Command::Fetch(msgid));
            }
            cx.notify();
        }
    }

    pub fn sort_by(&mut self, by: wayemail_store::Column, cx: &mut Context<Self>) {
        let descending = if self.sort.by == by { !self.sort.descending } else { by == wayemail_store::Column::Date };
        self.sort = Sort { by, descending };
        self.read(cx);
        cx.notify();
    }

    /// Does something to the selected thread.
    pub fn act(&mut self, verb: Verb, cx: &mut Context<Self>) {
        if let Some(thrid) = self.selected {
            self.act_on(thrid, verb, cx);
        }
    }

    pub fn act_on(&mut self, thrid: u64, verb: Verb, cx: &mut Context<Self>) {
        let Some(store) = &mut self.store else {
            return;
        };
        let done = store.messages(thrid).and_then(|messages| {
            let actions = thread::actions(&messages, verb);
            for (msgid, action) in &actions {
                store.act(*msgid, *action)?;
            }
            Ok(!actions.is_empty())
        });
        match done {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                cx.show_toast(Toast::new(format!("That couldn't be done: {error}")).kind(ToastKind::Error));
                return;
            }
        }
        self.send(Command::SyncNow);
        self.rows.remove(&thrid);
        let leaves = verb == Verb::Delete || (verb == Verb::Archive && self.view == View::Inbox);
        if leaves {
            let next = thread::after(&self.threads, thrid);
            self.threads.retain(|thread| *thread != thrid);
            if self.selected == Some(thrid) {
                match next {
                    Some(next) => return self.open(next, cx),
                    None => self.close(cx),
                }
            }
        } else if verb == Verb::Unread && self.selected == Some(thrid) {
            // Left open it would only be read again.
            self.close(cx);
        }
        self.read(cx);
        cx.notify();
    }

    /// Star or unstar, read or unread: whichever isn't so yet.
    pub fn toggle_star(&mut self, thrid: u64, cx: &mut Context<Self>) {
        let starred = self.row(thrid).is_some_and(|row| row.starred);
        self.act_on(thrid, if starred { Verb::Unstar } else { Verb::Star }, cx);
    }

    fn toggle_read(&mut self, thrid: u64, cx: &mut Context<Self>) {
        let unread = self.row(thrid).is_some_and(|row| row.unread > 0);
        self.act_on(thrid, if unread { Verb::Read } else { Verb::Unread }, cx);
    }

    /// Goes up or down the list.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.selected.and_then(|thrid| self.threads.iter().position(|thread| *thread == thrid));
        let next = match at {
            Some(at) => at.saturating_add_signed(by).min(self.threads.len().saturating_sub(1)),
            None => 0,
        };
        if let Some(&thrid) = self.threads.get(next)
            && self.selected != Some(thrid)
        {
            self.open(thrid, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke.modifiers;
        let typed = event.keystroke.key_char.as_deref();
        let key = event.keystroke.key.as_str();
        // A key held down goes on through the list, but does things only once: each of these
        // selects the next conversation, and held they'd go through the whole inbox.
        if event.is_held && !matches!(key, "j" | "k" | "up" | "down") {
            return;
        }
        if keys.control || keys.alt || keys.platform {
            if keys.control && key == "r" {
                self.refresh(cx);
            }
            return;
        }
        if !matches!(self.stage, Stage::Mail) {
            return;
        }
        match (typed, key) {
            (Some("#"), _) | (_, "delete") => self.act(Verb::Delete, cx),
            (_, "e") => self.act(Verb::Archive, cx),
            (_, "s") => {
                if let Some(thrid) = self.selected {
                    self.toggle_star(thrid, cx);
                }
            }
            (_, "j" | "down") => self.step(1, cx),
            (_, "k" | "up") => self.step(-1, cx),
            // Opens the first one if none is.
            (_, "o" | "enter") if self.selected.is_none() => self.step(0, cx),
            (_, "f5") => self.refresh(cx),
            (_, "escape") if self.menu.is_some() || self.settings_open => {
                self.menu = None;
                self.settings_open = false;
                cx.notify();
            }
            (_, "escape") => self.close(cx),
            _ => {}
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.send(Command::SyncNow);
        self.read(cx);
    }

    fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.settings.layout = layout;
        self.save_settings(cx);
        // Rows are of another height, so the place in the list is found again.
        if let Some(at) = self.selected.and_then(|thrid| self.threads.iter().position(|thread| *thread == thrid)) {
            self.list_scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        self.read(cx);
        cx.notify();
    }

    pub fn open_menu(&mut self, at: Point<Pixels>, thrid: u64, cx: &mut Context<Self>) {
        self.menu = Some((at, thrid));
        cx.notify();
    }

    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = self.selected;
        let row = selected.and_then(|thrid| self.row(thrid));
        let starred = row.as_ref().is_some_and(|row| row.starred);
        let button = |id: &'static str, icon, label: &'static str| {
            Button::icon_only(id, icon, label)
                .style(ButtonStyle::Plain)
                .disabled(selected.is_none())
        };
        let has_archive = self.view == View::Inbox || self.opened.iter().any(|opened| opened.header.labels.iter().any(|label| label == "\\Inbox"));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(38.))
            .px_2()
            .child(
                button("archive", icons::ARCHIVE, "Archive")
                    .disabled(selected.is_none() || !has_archive)
                    .on_click(cx.listener(|this, _, _, cx| this.act(Verb::Archive, cx))),
            )
            .child(button("delete", icons::TRASH, "Delete").on_click(cx.listener(|this, _, _, cx| this.act(Verb::Delete, cx))))
            .child(
                button("star", icons::STAR, if starred { "Remove star" } else { "Star" }).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(thrid) = selected {
                            this.toggle_star(thrid, cx);
                        }
                    },
                )),
            )
            .child(
                button("unread", icons::MAIL, "Mark as unread").on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(thrid) = selected {
                        this.toggle_read(thrid, cx);
                    }
                })),
            )
            .child(div().flex_1().min_w_0())
            .child(self.status(cx))
            .child(
                Button::icon_only("refresh", icons::REFRESH, "Look for new mail")
                    .style(ButtonStyle::Plain)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                div()
                    .relative()
                    .child(
                        Button::icon_only("settings", icons::SETTINGS, "Settings")
                            .style(ButtonStyle::Plain)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_open = !this.settings_open;
                                cx.notify();
                            })),
                    )
                    .when(self.settings_open, |this| this.child(self.settings_panel(cx))),
            )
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
        if let Some(what) = &self.unreadable {
            return line.child(text(what.clone()));
        }
        match &self.health {
            Health::Good => line,
            Health::NoKeyring => line
                .child(text("Your sign-in is in the keyring, which is locked or missing".into()))
                .child(
                    Button::new("try-keyring", "Try again")
                        .size(ButtonSize::Small)
                        .on_click(cx.listener(|this, _, _, cx| this.begin(cx))),
                ),
            Health::First { done, total } => line
                .child(Spinner::new("syncing").size(ButtonSize::Mini))
                .child(text(format!("Getting your mail: {done} of {total}").into())),
            Health::Offline => line
                .child(svg().data(icons::OFFLINE).size(px(14.)).flex_none().text_color(secondary))
                .child(text("Offline. What you do is sent when you're back".into())),
            Health::Problem(what) => line.child(text(what.clone())),
            Health::SignInAgain => line.child(text("Google asks you to sign in again".into())).child(
                Button::new("sign-in-again", "Sign in")
                    .style(ButtonStyle::Prominent)
                    .size(ButtonSize::Small)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let only = this.settings.account.clone().map(|address| Account { address });
                        this.sign_in(only, cx);
                    })),
            ),
        }
    }

    fn settings_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (this, closing) = (cx.entity().downgrade(), cx.entity().downgrade());
        let picked = Layout::ALL.iter().position(|layout| *layout == self.settings.layout).unwrap_or(0);
        let heading = |text: &'static str| div().text_size(px(12.)).text_color(theme.secondary_label).child(text);
        let panel = div()
            .id("settings-panel")
            .w(px(348.))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(14.))
            .rounded_smoothing(1.)
            .bg(theme.glass)
            .backdrop_blur(px(30.))
            .border_1()
            .border_color(theme.separator)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(move |_, _, cx| {
                closing
                    .update(cx, |this, cx| {
                        this.settings_open = false;
                        cx.notify();
                    })
                    .ok();
            })
            .child(heading("Layout"))
            .child(
                SegmentedControl::new("layout", Layout::ALL.map(Layout::name), picked)
                    .segment_width(106.)
                    .label("Layout")
                    .on_pick(move |at, _, cx| {
                        this.update(cx, |this, cx| this.set_layout(Layout::ALL[at], cx)).ok();
                    }),
            )
            .child(div().pt_1().child(heading("Account")))
            .child(div().truncate().child(SharedString::from(self.settings.account.clone().unwrap_or_default())))
            .child(div().flex().child(Button::new("another-account", "Use another account").on_click(cx.listener(
                |this, _, _, cx| {
                    this.settings_open = false;
                    this.sign_in(None, cx);
                },
            ))));
        div().absolute().bottom_0().right_0().child(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .offset(point(px(0.), px(8.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .priority(2_000),
        )
    }

    fn menu_view(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, thrid) = self.menu?;
        let row = self.row(thrid)?;
        let (this, closing) = (cx.entity().downgrade(), cx.entity().downgrade());
        let item = |label: &'static str, icon, verb| {
            let this = this.clone();
            MenuItem::new(label, move |_, cx| {
                this.update(cx, |this, cx| {
                    this.menu = None;
                    this.act_on(thrid, verb, cx);
                    cx.notify();
                })
                .ok();
            })
            .icon(icon)
        };
        let mut items = Vec::new();
        if self.view == View::Inbox {
            items.push(item("Archive", icons::ARCHIVE, Verb::Archive));
        }
        items.push(match row.unread {
            0 => item("Mark as unread", icons::MAIL, Verb::Unread),
            _ => item("Mark as read", icons::MAIL_OPEN, Verb::Read),
        });
        items.push(match row.starred {
            true => item("Remove star", icons::STAR, Verb::Unstar),
            false => item("Star", icons::STAR, Verb::Star),
        });
        items.push(item("Delete", icons::TRASH, Verb::Delete));
        Some(
            div().absolute().left(at.x).top(at.y - px(8.)).child(
                Menu::new("thread-menu")
                    .placement(MenuPlacement::Below)
                    .align(MenuAlign::Start)
                    .max_height(self.height * 0.65 - 12.)
                    .items(items)
                    .on_dismiss(move |_, cx| {
                        closing
                            .update(cx, |this, cx| {
                                this.menu = None;
                                cx.notify();
                            })
                            .ok();
                    }),
            ),
        )
    }

    /// What's shown in place of the mail, while there's none to show.
    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let secondary = cx.theme().secondary_label;
        let (title, text): (&str, SharedString) = match &self.stage {
            Stage::NoClientFile => (
                "Wayemail needs a Google client file",
                format!(
                    "Make a Desktop app OAuth client in the Google Cloud console, download its JSON file, and save it as {}",
                    places::client_file().display()
                )
                .into(),
            ),
            Stage::SigningIn { .. } => ("Answer in your browser", "Choose your account there, and allow Wayemail to use Gmail.".into()),
            _ => ("Sign in to Gmail", "Your browser opens at Google. Wayemail never sees your password.".into()),
        };
        let why = match &self.stage {
            Stage::SignedOut { why } => why.clone(),
            _ => None,
        };
        let button = match &self.stage {
            Stage::NoClientFile => {
                Button::new("look-again", "Look again").on_click(cx.listener(|this, _, _, cx| this.begin(cx)))
            }
            Stage::SigningIn { .. } => {
                Button::new("cancel", "Cancel").on_click(cx.listener(|this, _, _, cx| this.cancel_sign_in(cx)))
            }
            _ => Button::new("sign-in", "Sign in with Google")
                .style(ButtonStyle::Prominent)
                .on_click(cx.listener(|this, _, _, cx| this.sign_in(None, cx))),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .child(div().font_family(fonts::DISPLAY).text_size(px(20.)).font_weight(waykit::FontWeight::SEMIBOLD).child(title))
            .child(div().max_w(px(420.)).text_center().text_color(secondary).child(text))
            .children(why.map(|why| div().max_w(px(420.)).text_center().text_color(cx.theme().red).child(why)))
            .child(div().pt_1().child(button.size(ButtonSize::Large)))
    }
}

fn read_store(
    store: &Store,
    view: &View,
    sort: Sort,
    selected: Option<u64>,
    kept: &HashMap<u64, Arc<Readable>>,
) -> wayemail_store::Result<Read> {
    let opened = match selected {
        None => None,
        Some(thrid) => {
            let mut messages = Vec::new();
            for header in store.messages(thrid)? {
                let body = match kept.get(&header.msgid) {
                    Some(body) => Some(body.clone()),
                    None => store.body(header.msgid)?.map(|raw| Arc::new(readable(&raw))),
                };
                let lacks_body = body.is_none() && store.lacks_body(header.msgid)?;
                messages.push((header, body, lacks_body));
            }
            Some(messages)
        }
    };
    Ok(Read {
        threads: store.thread_ids(view, sort)?,
        unread: store.unread_by_view()?,
        labels: store.labels()?,
        opened,
    })
}

/// The same color, unseen: for fading in from.
pub fn clear(mut color: waykit::Rgba) -> waykit::Rgba {
    color.alpha = 0.;
    color
}

impl Render for Mail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        waykit::theme_window(window, cx);
        let size = window.viewport_size();
        (self.width, self.height) = (f32::from(size.width), f32::from(size.height));
        let theme = cx.theme();
        let separator = theme.separator;
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.window)
            .text_color(theme.label)
            .text_size(px(13.))
            .font(fonts::ui())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key));
        if !matches!(self.stage, Stage::Mail) {
            return root.child(self.welcome(cx)).child(toasts().placement(ToastPlacement::Bottom));
        }
        let below = self.settings.layout == Layout::ReadingBelow;
        let sidebar = self.sidebar(cx).into_any_element();
        let sidebar_width = if self.settings.layout == Layout::SlimSidebar { 52. } else { 210. };
        let list = self.list(cx).into_any_element();
        let reading = self.reading(cx).into_any_element();
        let panes = div().flex_1().min_w_0().min_h_0().flex().bg(theme.content).overflow_hidden();
        let panes = if below {
            panes
                .flex_col()
                .child(div().flex_none().h(px((self.height - 38.) * 0.42)).child(list))
                .child(div().flex_none().h(px(1.)).bg(separator))
        } else {
            let width = ((self.width - sidebar_width) * 0.4).clamp(220., 340.);
            panes
                .child(div().flex_none().w(px(width)).h_full().child(list))
                .child(div().flex_none().w(px(1.)).h_full().bg(separator))
        }
        .child(div().flex_1().min_w_0().min_h_0().child(reading));
        root.child(self.toolbar(cx))
            .child(div().flex_1().min_h_0().flex().child(sidebar).child(panes))
            .children(self.menu_view(cx))
            .child(toasts().placement(ToastPlacement::Bottom))
    }
}

impl Drop for Mail {
    fn drop(&mut self) {
        self.send(Command::Stop);
    }
}

pub fn open(demo: Option<PathBuf>, cx: &mut App) {
    use waykit::{Bounds, WindowBounds, WindowOptions, size};
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("wayemail".into()),
        ..Default::default()
    };
    if let Err(error) = cx.open_window(options, |window, cx| cx.new(|cx| Mail::new(demo, window, cx))) {
        eprintln!("wayemail: the window couldn't be opened: {error}");
        cx.quit();
    }
}
