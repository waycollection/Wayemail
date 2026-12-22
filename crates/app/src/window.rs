//! The window: what it knows, what it does, and how its parts are arranged.

use crate::{
    bus::{About, Asked, Bus, Choice},
    composer::Answer,
    fonts,
    held::{Health, Held},
    html_view::{Body, Fonts, Laid},
    motion::Shift,
    outbox::{self, Waiting},
    pictures::Pictures,
    places,
    settings::{self, Layout, Notify, Settings},
    summaries::{self, News, Summaries},
    thread::{self, Verb},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wayemail_auth::{Account, AuthError, ClientFile};
use wayemail_store::{Column, Filter, Folder, Habit, Header, Place, Query, Sort, Store, ThreadRow, View};
use wayemail_sync::{Command, Event, now};
use waykit::{
    ActiveTheme as _, App, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, MotionDurationExt as _, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, ScrollHandle, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window,
    components::{
        Button, ButtonSize, ButtonStyle, ShowToast as _, TextArea, Toast, ToastKind, ToastPlacement, toasts,
    },
    div, ease_in_out, point,
    prelude::*,
    px,
};

/// How long hovering takes to show, as everywhere in waykit's apps.
pub const HOVER: Duration = Duration::from_millis(64);

/// And how long being picked does.
pub const PICKED: Duration = Duration::from_millis(160);

/// How often the syncs are listened to.
const LISTEN_EVERY: Duration = Duration::from_millis(100);

/// How long an archived or deleted conversation can be called back.
const UNDO: Duration = Duration::from_secs(8);

/// The window's zooms, as Wayplorer's.
const ZOOMS: [f32; 9] = [0.67, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2.];

/// The strip a pane is resized by.
pub const EDGE: f32 = 5.;

/// How long mail that matters stays on top while it isn't read, in seconds.
const TOP_FOR: i64 = 14 * 24 * 60 * 60;

/// More conversations than this are done something to in the background.
const MANY: usize = 100;

/// A thread, and the account it's in.
pub type Key = (usize, u64);

/// What stands between the user and their mail, if anything.
#[derive(Clone)]
pub enum Stage {
    NoClientFile,
    SignedOut { why: Option<SharedString> },
    SigningIn { cancel: Arc<AtomicBool> },
    Mail,
}

/// Whose mail is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Every,
    One(usize),
}

/// A message of the open thread.
#[derive(Clone)]
pub struct Opened {
    pub header: Header,
    /// Nothing while it's on its way.
    pub body: Option<Arc<Body>>,
    /// Google couldn't give it.
    pub lacks_body: bool,
    /// The user wrote to its sender before.
    pub known: bool,
    pub unfolded: bool,
    /// A very long text shown whole.
    pub whole: bool,
    /// Its pictures from the internet were allowed, this once.
    pub pictures: bool,
    /// As text only, or not, whatever the setting says.
    pub as_text: Option<bool>,
}

/// What's open over the window.
#[derive(Clone, PartialEq)]
pub enum Panel {
    Settings,
    Labels,
    Snooze,
    /// What's done to the whole list.
    List,
    /// Whose mail is shown, and whose could be.
    Accounts,
    /// What isn't out yet.
    Outbox,
    /// The right-click menu of the selection.
    Menu(Point<Pixels>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Resize {
    Sidebar,
    List,
    Height,
}

/// What an account's settings are typed in.
pub struct Editing {
    pub address: String,
    pub name: Entity<TextArea>,
    pub signature: Entity<TextArea>,
}

/// A message, its body if it's here, and whether it couldn't be had.
type ReadMessage = (Header, Option<Arc<Body>>, bool, bool);

/// What's read of the stores in the background, all at once.
struct Read {
    threads: Vec<Key>,
    /// For each account.
    counts: Vec<(HashMap<View, u32>, Vec<String>, Vec<Waiting>)>,
    opened: Option<Vec<ReadMessage>>,
    top: HashSet<Key>,
}

pub struct Mail {
    pub settings: Settings,
    pub stage: Stage,
    pub client: Option<ClientFile>,
    pub bus: Option<Bus>,
    pub summaries: Option<Summaries>,
    pub summing: summaries::State,
    pub held: Vec<Held>,
    /// The mail kept here couldn't be read, the last time it was tried.
    pub unreadable: Option<SharedString>,
    pub scope: Scope,
    pub view: View,
    pub sort: Sort,
    pub threads: Vec<Key>,
    /// Those that go first, as they matter most.
    pub top: HashSet<Key>,
    pub rows: HashMap<Key, ThreadRow>,
    /// The first list was read: an empty one really is empty.
    pub listed: bool,
    pub selected: HashSet<Key>,
    /// Where the keys go on from, and where a range began.
    pub cursor: Option<Key>,
    anchor: Option<Key>,
    pub opened: Vec<Opened>,
    pub pictures: Pictures,
    pub fonts: Option<Rc<Fonts>>,
    /// The open messages, laid out.
    pub laid: HashMap<u64, Laid>,
    /// A link that goes elsewhere than it says: what it says, and where it goes.
    pub leaving: Option<(String, String)>,
    reading: bool,
    read_again: bool,
    /// The thread was just opened: it's marked read once it's here.
    mark_read: bool,
    /// Something done to so many conversations that it takes a while.
    pub busy: bool,
    pub panel: Option<Panel>,
    /// The panel a click beside it just closed: the click may be on the button that opened it.
    closed: Option<(Panel, Instant)>,
    pub editing: Option<Editing>,
    /// The account asked about removing.
    pub removing: Option<String>,
    pub new_label: Entity<TextArea>,
    pub search_field: Entity<TextArea>,
    pub search: Option<Search>,
    pub resizing: Option<(Resize, f32, f32)>,
    /// What can still be undone, the last last.
    undo: Vec<Undo>,
    pub focus: FocusHandle,
    pub list_scroll: UniformListScrollHandle,
    pub sidebar_scroll: ScrollHandle,
    pub reading_scroll: ScrollHandle,
    pub panel_scroll: ScrollHandle,
    pub width: f32,
    pub height: f32,
    /// Counts the lists gone to: each comes in once.
    pub place: usize,
    /// Another list was gone to, and isn't here yet.
    arriving: bool,
    /// Rows on their way to their places.
    pub shift: Option<Shift>,
    /// The panel that's open, and since when.
    pub panel_since: (Option<Panel>, Instant),
    /// How far the wheel turned towards another size of messages.
    pub wheel: f32,
}

/// What's looked for.
pub struct Search {
    pub typed: String,
    /// What Gmail found besides, by account, and whether it's still looking.
    pub gmail: HashMap<usize, Vec<Place>>,
    pub asked: bool,
}

/// Actions still waiting, by account, or a thread snoozed.
#[derive(Clone)]
enum Undo {
    Actions(Vec<(usize, Vec<i64>)>),
    Snooze(Vec<Key>),
}

impl Mail {
    pub fn new(demo: Option<Vec<(String, PathBuf)>>, cx: &mut Context<Self>) -> Self {
        let new_label = cx.new(|cx| TextArea::single_line(cx).placeholder("New label"));
        cx.subscribe(&new_label, |this, field, event: &waykit::components::TextAreaEvent, cx| {
            if let waykit::components::TextAreaEvent::Submitted(name) = event {
                let name = name.trim().trim_matches('/').to_owned();
                if !name.is_empty() && !name.starts_with('\\') {
                    field.update(cx, |field, cx| field.clear(cx));
                    this.act(Verb::Label(name, true), cx);
                }
            }
        })
        .detach();
        let search_field = cx.new(|cx| TextArea::single_line(cx).placeholder("Search mail"));
        cx.subscribe(&search_field, |this, field, event: &waykit::components::TextAreaEvent, cx| {
            let typed = field.read(cx).text(cx);
            match event {
                waykit::components::TextAreaEvent::Submitted(_) => this.search_gmail(cx),
                _ => this.look_for(typed, cx),
            }
        })
        .detach();
        let mut this = Self {
            settings: Settings::read(&places::settings()),
            stage: Stage::SignedOut { why: None },
            client: None,
            bus: None,
            summaries: None,
            summing: summaries::State::Off,
            held: Vec::new(),
            unreadable: None,
            scope: Scope::One(0),
            view: View::Inbox,
            sort: Sort::default(),
            threads: Vec::new(),
            top: HashSet::new(),
            rows: HashMap::new(),
            listed: false,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            opened: Vec::new(),
            pictures: Pictures::default(),
            fonts: None,
            laid: HashMap::new(),
            leaving: None,
            reading: false,
            read_again: false,
            mark_read: false,
            busy: false,
            panel: None,
            closed: None,
            editing: None,
            removing: None,
            new_label,
            search_field,
            search: None,
            resizing: None,
            undo: Vec::new(),
            focus: cx.focus_handle(),
            list_scroll: UniformListScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            reading_scroll: ScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            width: 1280.,
            height: 800.,
            place: 0,
            arriving: true,
            shift: None,
            panel_since: (None, Instant::now()),
            wheel: 0.,
        };
        if let Some(demo) = demo {
            this.settings.accounts.clear();
            for (address, file) in demo {
                let color = this.settings.free_color();
                this.settings.accounts.push(settings::Account { address: address.clone(), color, ..Default::default() });
                this.held.extend(Held::open_file(&address, &file).ok());
            }
            this.stage = Stage::Mail;
            this.scope_at_first();
            #[cfg(debug_assertions)]
            this.show_for_picture();
            this.read(cx);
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
                "thread" => (self.selected, self.cursor) = (HashSet::from([(0, 1)]), Some((0, 1))),
                "many" => self.selected = HashSet::from([(0, 1), (0, 2), (0, 3)]),
                "settings" => self.panel = Some(Panel::Settings),
                "labels" => self.panel = Some(Panel::Labels),
                "snooze" => self.panel = Some(Panel::Snooze),
                "list" => self.panel = Some(Panel::List),
                "accounts" => self.panel = Some(Panel::Accounts),
                "outbox" => self.panel = Some(Panel::Outbox),
                "search" => {
                    self.search = Some(Search { typed: "from:omar".into(), gmail: HashMap::new(), asked: false });
                }
                "menu" => self.panel = Some(Panel::Menu(point(px(320.), px(200.)))),
                "progress" => self.held[0].health = Health::First { done: 4653, total: 10855 },
                "offline" => self.held[0].health = Health::Offline,
                "again" => self.held[0].health = Health::SignInAgain,
                "empty" => self.view = View::Drafts,
                "archived" => self.view = View::Archived,
                "removing" => self.removing = Some(self.held[0].address.clone()),
                "welcome" => self.stage = Stage::SignedOut { why: Some("Wayemail wasn't allowed to use your Gmail".into()) },
                "no-file" => self.stage = Stage::NoClientFile,
                _ => {
                    if let Some(at) = what.strip_prefix("open-").and_then(|at| at.parse().ok()) {
                        (self.selected, self.cursor) = (HashSet::from([(0, at)]), Some((0, at)));
                    }
                }
            }
        }
    }

    fn scope_at_first(&mut self) {
        self.scope = if self.held.len() > 1 { Scope::Every } else { Scope::One(0) };
        self.view = View::Inbox;
    }

    // --- Accounts ---

    /// Looks for what's needed to start, and starts if it's all there.
    pub fn begin(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        match ClientFile::read(&places::client_file()) {
            Ok(client) => self.client = Some(client),
            Err(AuthError::NoClientFile) => return self.stage = Stage::NoClientFile,
            Err(error) => return self.stage = Stage::SignedOut { why: Some(error.to_string().into()) },
        }
        // The old ones end before new ones begin on the same mail.
        self.held.clear();
        let mut why = None;
        for account in &self.settings.accounts {
            match Held::open(&account.address, self.client.as_ref()) {
                Ok(held) => self.held.push(held),
                Err(error) => why = Some(error.into()),
            }
        }
        self.forget_selection();
        self.scope_at_first();
        if self.held.is_empty() {
            self.stage = Stage::SignedOut { why };
        } else {
            self.stage = Stage::Mail;
            self.unreadable = why;
            // Only if every account was read: one that wasn't may still need its files.
            if self.unreadable.is_none() {
                let written = self.written();
                std::thread::spawn(move || crate::attached::tidy(&places::outgoing(), &written, Duration::from_secs(24 * 60 * 60)));
            }
            self.sum_up();
            self.read(cx);
        }
    }

    /// Starts the model on the mail that's here, or stops it, as the settings say.
    pub fn sum_up(&mut self) {
        let files: Vec<PathBuf> = self.held.iter().filter(|held| held.worker.is_some()).filter_map(|held| places::mail(&held.address).ok()).collect();
        if !self.settings.ai || files.is_empty() {
            self.summaries = None;
            self.summing = summaries::State::Off;
        } else if let Some(summaries) = &self.summaries {
            summaries.set_accounts(files);
        } else {
            self.summaries = Some(Summaries::start(files));
        }
    }

    /// Starts an account's sync again, after signing in or unlocking the keyring.
    pub fn restart(&mut self, address: &str, cx: &mut Context<Self>) {
        let client = self.client.clone();
        if let Some(held) = self.held.iter_mut().find(|held| held.address == address) {
            held.worker = None;
            match Held::open(address, client.as_ref()) {
                Ok(new) => *held = new,
                Err(error) => held.health = Health::Problem(error.into()),
            }
        }
        self.read(cx);
        cx.notify();
    }

    /// Signs in, with `only` this account if it's one that was signed in before.
    pub fn sign_in(&mut self, only: Option<Account>, cx: &mut Context<Self>) {
        self.panel = None;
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
                    this.signed_in(result, cx);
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

    fn signed_in(&mut self, result: Result<Account, AuthError>, cx: &mut Context<Self>) {
        let account = match result {
            Ok(account) => account,
            Err(error) => {
                let why: Option<SharedString> = (error != AuthError::Cancelled).then(|| error.to_string().into());
                // The mail kept here is still here.
                if self.held.is_empty() {
                    self.stage = Stage::SignedOut { why };
                } else {
                    self.stage = Stage::Mail;
                    if let Some(why) = why {
                        cx.show_toast(Toast::new(why).kind(ToastKind::Error));
                    }
                }
                return;
            }
        };
        self.stage = Stage::Mail;
        if self.held.iter().any(|held| held.address == account.address) {
            return self.restart(&account.address, cx);
        }
        if !self.settings.accounts.iter().any(|known| known.address == account.address) {
            let color = self.settings.free_color();
            self.settings.accounts.push(settings::Account { address: account.address.clone(), color, ..Default::default() });
            self.save_settings(cx);
        }
        match Held::open(&account.address, self.client.as_ref()) {
            Ok(held) => {
                self.held.push(held);
                self.forget_selection();
                self.scope_at_first();
                self.sum_up();
            }
            Err(error) => {
                self.unreadable = Some(error.into());
            }
        }
        self.read(cx);
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Stage::SigningIn { cancel } = &self.stage {
            cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// What's in every draft, and in what's on its way out.
    fn written(&self) -> Vec<String> {
        let of = |held: &Held| {
            let drafts = held.store.drafts()?.into_iter().map(|draft| draft.content);
            Ok::<_, wayemail_store::Error>(drafts.chain(held.store.outbox()?.into_iter().map(|message| message.content)).collect::<Vec<_>>())
        };
        self.held.iter().flat_map(|held| of(held).unwrap_or_default()).collect()
    }

    /// Logs an account out of Wayemail, and nowhere else: its token leaves the keyring, and its mail
    /// this computer. Google and every other app stay as they are.
    pub fn remove_account(&mut self, address: &str, cx: &mut Context<Self>) {
        self.removing = None;
        self.editing = None;
        // Its sync ends here.
        self.held.retain(|held| held.address != address);
        self.settings.accounts.retain(|account| account.address != address);
        self.save_settings(cx);
        self.undo.clear();
        self.sum_up();
        self.forget_selection();
        self.scope_at_first();
        if self.held.is_empty() {
            self.panel = None;
            self.stage = Stage::SignedOut { why: None };
        }
        let account = Account { address: address.to_owned() };
        let file = places::mail(address);
        let written = self.written();
        let done = cx.background_executor().spawn(async move {
            let forgotten = wayemail_auth::forget(&account);
            // The sync may still be on its last command.
            std::thread::sleep(Duration::from_millis(300));
            if let Ok(file) = file {
                for end in ["", "-wal", "-shm"] {
                    let mut name = file.clone().into_os_string();
                    name.push(end);
                    std::fs::remove_file(name).ok();
                }
            }
            // Files and pictures of its mail as well. Others' are got again when they're wanted.
            for kept in ["opened", "pictures"] {
                std::fs::remove_dir_all(places::cache(kept)).ok();
            }
            crate::attached::tidy(&places::outgoing(), &written, Duration::from_secs(10 * 60));
            forgotten.map_err(|_| "The keyring is locked, so the sign-in is still in it")
        });
        cx.spawn(async move |_, cx| {
            let result = done.await;
            cx.update(|cx| {
                cx.show_toast(match result {
                    Ok(()) => Toast::new("Logged out").kind(ToastKind::Success),
                    Err(why) => Toast::new(why).kind(ToastKind::Warning).stays(Duration::from_secs(12)),
                });
            });
        })
        .detach();
        self.read(cx);
        cx.notify();
    }

    pub fn save_settings(&self, cx: &mut Context<Self>) {
        if let Err(error) = self.settings.save(&places::settings()) {
            cx.show_toast(Toast::new(format!("Settings couldn't be saved: {error}")).kind(ToastKind::Error));
        }
    }

    /// Hears what the syncs have to say.
    fn listen(&mut self, cx: &mut Context<Self>) {
        let (mut changed, mut heard) = (false, false);
        let news: Vec<News> = self.summaries.iter().flat_map(|summaries| summaries.news.try_iter()).collect();
        for news in news {
            match news {
                News::Changed => changed = true,
                News::State(state) => {
                    self.summing = state;
                    heard = true;
                }
            }
        }
        for at in 0..self.held.len() {
            let before = self.held[at].health.clone();
            for event in self.held[at].listen() {
                match event {
                    Event::Changed => changed = true,
                    Event::Found { words, threads } => {
                        if let Some(search) = self.search.as_mut().filter(|search| search.typed.trim() == words) {
                            search.gmail.insert(at, threads);
                            changed = true;
                        }
                    }
                    Event::NotSent { id, why } => {
                        changed = true;
                        // Nobody would know otherwise.
                        if cx.active_window().is_none()
                            && let Some(bus) = &self.bus
                        {
                            bus.tell("A message couldn't be sent", &format!("{why}. It's in the outbox"), None);
                        }
                        let (this, account) = (cx.entity().downgrade(), self.held[at].address.clone());
                        cx.show_toast(
                            Toast::new(format!("A message couldn't be sent: {why}"))
                                .kind(ToastKind::Error)
                                .stays(Duration::from_secs(60))
                                .action("Edit", move |_, cx| {
                                    this.update(cx, |this, cx| this.call_back(&account, id, cx)).ok();
                                }),
                        );
                    }
                    Event::NewMail(new) => self.tell_of(at, new, cx),
                    Event::Woken(threads) => self.tell_of_woken(at, &threads),
                    Event::ActionRefused { why, .. } => {
                        cx.show_toast(Toast::new(format!("Gmail didn't do that: {why}")).kind(ToastKind::Warning));
                    }
                    _ => {}
                }
            }
            heard |= self.held[at].health != before;
        }
        if changed {
            if let Some(summaries) = &self.summaries {
                summaries.look();
            }
            if let Some(bus) = &self.bus {
                // Read on a phone meanwhile, or gone: nothing to tell of any more.
                bus.forget(|about| {
                    let held = self.held.iter().find(|held| held.address == about.account);
                    let messages = held.and_then(|held| held.store.messages(Folder::AllMail, about.thrid).ok()).unwrap_or_default();
                    messages.iter().find(|message| message.msgid == about.msgid).is_none_or(|message| message.seen)
                });
            }
            self.read(cx);
        }
        if heard {
            cx.notify();
        }
    }

    /// Whether it stays without a window: to get mail, or to send what's still waiting.
    pub fn goes_on(&self) -> bool {
        let signed_in = matches!(self.stage, Stage::Mail) && self.held.iter().any(|held| held.worker.is_some());
        signed_in && self.settings.background
    }

    /// Whether something done here is about to be sent: closing the window doesn't take it back.
    pub fn is_sending(&self) -> bool {
        self.held.iter().filter(|held| held.worker.is_some() && !matches!(held.health, Health::Offline | Health::SignInAgain)).any(|held| {
            let soon = |due: Option<i64>| due.is_some_and(|due| due <= now() + 60);
            soon(held.store.next_outgoing(0).ok().flatten()) || soon(held.store.next_due(-1).ok().flatten())
        })
    }

    /// Tells of mail that arrived, unless the user is looking at the window, or wants no more of it.
    fn tell_of(&mut self, at: usize, mut new: Vec<Header>, cx: &mut Context<Self>) {
        let several = self.held.len() > 1;
        let Some(held) = self.held.get_mut(at) else {
            return;
        };
        let account = crate::held::settings_of(&self.settings.accounts, &held.address).cloned().unwrap_or_default();
        // How much each matters, if that's asked for.
        wayemail_sync::sort(&mut held.store, &held.address).ok();
        new.retain(|header| {
            let row = held.store.rows(Folder::AllMail, &[header.thrid]).ok().and_then(|mut rows| rows.pop());
            match account.notify {
                Notify::All => true,
                Notify::People => !header.bulk || row.is_some_and(|row| row.priority >= wayemail_sync::IMPORTANT),
                Notify::Important => row.is_some_and(|row| row.priority >= wayemail_sync::IMPORTANT),
                Notify::Nothing => false,
            }
        });
        let Some(bus) = &self.bus else {
            return;
        };
        if new.is_empty() || cx.active_window().is_some() {
            return;
        }
        let whose = if several { format!(" · {}", account.shown()) } else { String::new() };
        if new.len() > 3 {
            let names: Vec<&str> = new.iter().take(4).map(|header| sender(header)).collect();
            return bus.tell(&format!("{} new messages{whose}", new.len()), &names.join(", "), None);
        }
        for header in &new {
            let about = About { account: held.address.clone(), thrid: header.thrid, msgid: header.msgid };
            let subject = if header.subject.trim().is_empty() { "No subject" } else { &header.subject };
            bus.tell(&format!("{}{whose}", sender(header)), subject, Some(about));
        }
    }

    fn tell_of_woken(&self, at: usize, threads: &[u64]) {
        let (Some(bus), Some(held)) = (&self.bus, self.held.get(at)) else {
            return;
        };
        for row in held.store.rows(Folder::AllMail, threads).unwrap_or_default() {
            let msgid = held.store.messages(Folder::AllMail, row.thrid).ok().and_then(|messages| Some(messages.last()?.msgid));
            let about = msgid.map(|msgid| About { account: held.address.clone(), thrid: row.thrid, msgid });
            bus.tell(&format!("Snoozed until now: {}", row.senders), &row.subject, about);
        }
    }

    /// Does what was asked from outside the window. Says whether the window is to come forward.
    pub fn asked(&mut self, asked: &Asked, cx: &mut Context<Self>) -> bool {
        match asked {
            Asked::Show { .. } => true,
            Asked::Write { address, .. } => {
                if let Some((to, subject, text)) = crate::composer::mailto(address) {
                    self.write_with(to, subject, text, cx);
                }
                // With no account to write from, the window says what's missing.
                self.writing_account().is_none()
            }
            Asked::About { about: None, .. } => true,
            Asked::About { about: Some(about), choice, .. } => {
                let Some(at) = self.held.iter().position(|held| held.address == about.account) else {
                    return true;
                };
                let key = (at, about.thrid);
                match choice {
                    Choice::Archive | Choice::Read => {
                        // Of the inbox, whatever is looked at now.
                        let (scope, view) = (self.scope, std::mem::replace(&mut self.view, View::Inbox));
                        let search = self.search.take();
                        self.act_on(vec![key], if *choice == Choice::Archive { Verb::Archive } else { Verb::Read }, cx);
                        (self.scope, self.view, self.search) = (scope, view, search);
                        self.read(cx);
                        false
                    }
                    Choice::Open => {
                        self.go(Scope::One(at), View::Inbox, cx);
                        self.open(key, cx);
                        true
                    }
                    Choice::Reply => {
                        self.answer_message(at, about.thrid, about.msgid, cx);
                        false
                    }
                }
            }
        }
    }

    fn send(&self, account: usize, command: Command) {
        if let Some(held) = self.held.get(account) {
            held.send(command);
        }
    }

    // --- Reading the stores ---

    /// The accounts whose mail is shown.
    pub fn shown_accounts(&self) -> Vec<usize> {
        match self.scope {
            Scope::Every => (0..self.held.len()).collect(),
            Scope::One(at) => (at..self.held.len().min(at + 1)).collect(),
        }
    }

    /// The one conversation that's open.
    pub fn open_key(&self) -> Option<Key> {
        match self.selected.len() {
            1 => self.selected.iter().next().copied(),
            _ => None,
        }
    }

    /// Reads the list, the counts and the open thread again, in the background. Asked for again
    /// meanwhile, it's done once more after that.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            self.read_again = true;
            return;
        }
        self.reading = true;
        let readers: Vec<_> = self.held.iter().map(|held| held.reader.clone()).collect();
        let shown = self.shown_accounts();
        let (view, sort, open) = (self.view.clone(), self.effective_sort(), self.open_key());
        let filter = if view == View::Inbox { self.settings.filter } else { crate::settings::Filter::Everything };
        let kept_filter = match filter {
            crate::settings::Filter::Everything => Filter::Everything,
            crate::settings::Filter::People => Filter::NoSubscriptions,
            crate::settings::Filter::Newsletters => Filter::OnlySubscriptions,
            crate::settings::Filter::Unread => Filter::Unread,
        };
        let zone = jiff::Zoned::now().offset().seconds();
        let query = self.search.as_ref().map(|search| Query::read(&search.typed, now(), i64::from(zone)));
        let gmail = self.search.as_ref().map(|search| search.gmail.clone()).unwrap_or_default();
        let sorting = self.settings.sorting && view == View::Inbox && sort.by == Column::Date && sort.descending;
        // Read by now, but still where it was found: nothing jumps away from under the pointer.
        let stay = if sorting && !self.arriving { self.top.clone() } else { HashSet::new() };
        let folder = self.folder();
        let looked = self.search.as_ref().map(|search| (search.typed.clone(), search.gmail.len()));
        let asked = (self.scope, view.clone(), sort, open, readers.len(), filter, looked);
        let kept: HashMap<u64, Arc<Body>> = self
            .opened
            .iter()
            .filter_map(|opened| Some((opened.header.msgid, opened.body.clone()?)))
            .collect();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let (mut lists, mut counts, mut opened) = (Vec::new(), Vec::new(), None);
                    let mut top: HashSet<Key> = HashSet::new();
                    for (at, reader) in readers.iter().enumerate() {
                        let store = reader.lock().unwrap_or_else(PoisonError::into_inner);
                        counts.push((store.unread_by_view()?, store.labels()?, outbox::waiting(&store)?));
                        if shown.contains(&at) {
                            let mut list = match &query {
                                Some(query) => store.search(query, 2000)?,
                                None => store.list(&view, sort, kept_filter)?,
                            };
                            // What only Gmail found, among the rest by date.
                            for place in gmail.get(&at).into_iter().flatten() {
                                if !list.iter().any(|known| known.thrid == place.thrid) {
                                    list.push(place.clone());
                                }
                            }
                            if !gmail.is_empty() {
                                list.sort_by_key(|place| std::cmp::Reverse(place.date));
                            }
                            if sorting && query.is_none() {
                                top.extend(store.top(&view, now() - TOP_FOR)?.into_iter().map(|thrid| (at, thrid)));
                            }
                            lists.push((at, list));
                        }
                        if let Some((account, thrid)) = open
                            && account == at
                        {
                            opened = Some(read_thread(&store, folder, thrid, &kept)?);
                        }
                    }
                    if query.is_none() {
                        top.extend(stay);
                    }
                    let mut threads = merge(lists, sort);
                    // What matters most and wasn't seen yet goes first, each part still in order.
                    threads.sort_by_key(|key| !top.contains(key));
                    Ok::<_, wayemail_store::Error>(Read { threads, counts, opened, top })
                })
                .await;
            this.update(cx, |this, cx| {
                this.reading = false;
                let looked = this.search.as_ref().map(|search| (search.typed.clone(), search.gmail.len()));
                let filter = if this.view == View::Inbox { this.settings.filter } else { crate::settings::Filter::Everything };
                let current =
                    asked == (this.scope, this.view.clone(), this.effective_sort(), this.open_key(), this.held.len(), filter, looked);
                this.unreadable = None;
                match read {
                    Ok(read) if current => this.show(read, cx),
                    Ok(_) => this.read_again = true,
                    Err(error) => this.unreadable = Some(format!("The mail kept here can't be read: {error}").into()),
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
        if std::mem::take(&mut self.arriving) {
            self.place += 1;
            self.shift = None;
        } else {
            self.follow_rows(&read.threads);
        }
        self.threads = read.threads;
        self.top = read.top;
        for (held, (unread, labels, waiting)) in self.held.iter_mut().zip(read.counts) {
            (held.unread, held.labels, held.waiting) = (unread, labels, waiting);
        }
        self.listed = true;
        self.rows.clear();
        let Some(messages) = read.opened else {
            if self.selected.len() > 1 {
                // What left the list isn't done anything to any more.
                let there: HashSet<Key> = self.threads.iter().copied().collect();
                self.selected.retain(|key| there.contains(key));
            }
            return;
        };
        if messages.is_empty() {
            // Gone at Google meanwhile.
            return self.forget_selection();
        }
        let Some((account, _)) = self.open_key() else {
            return;
        };
        self.laid.retain(|msgid, _| messages.iter().any(|(header, ..)| header.msgid == *msgid));
        let first_unread = messages.iter().position(|(header, ..)| !header.seen);
        let newest = messages.len() - 1;
        let before = std::mem::take(&mut self.opened);
        self.opened = messages
            .into_iter()
            .enumerate()
            .map(|(at, (header, body, lacks_body, wrote_to))| {
                let known = before.iter().find(|opened| opened.header.msgid == header.msgid);
                Opened {
                    // Newest open, and what wasn't read yet.
                    unfolded: known.map_or_else(
                        || at == newest || first_unread.is_some_and(|first| at >= first),
                        |known| known.unfolded,
                    ),
                    whole: known.is_some_and(|known| known.whole),
                    pictures: known.is_some_and(|known| known.pictures),
                    as_text: known.and_then(|known| known.as_text),
                    header,
                    body,
                    lacks_body,
                    known: wrote_to,
                }
            })
            .collect();
        for opened in &self.opened {
            let asked = before.iter().any(|known| known.header.msgid == opened.header.msgid);
            if opened.unfolded && opened.body.is_none() && !asked {
                self.send(account, Command::Fetch(opened.header.msgid));
            }
        }
        if std::mem::take(&mut self.mark_read) {
            // Nobody picked this: a menu that's open meanwhile stays.
            let panel = self.panel.clone();
            self.act(Verb::Read, cx);
            self.panel = panel;
        }
    }

    /// Sees which rows came or left, for the others to move there.
    fn follow_rows(&mut self, after: &[Key]) {
        self.shift = Shift::between(&self.threads, after).or(self.shift);
    }

    /// Only the layout with columns can be sorted by them.
    fn effective_sort(&self) -> Sort {
        if self.settings.layout == Layout::ReadingBelow { self.sort } else { Sort::default() }
    }

    /// The folder what's listed is in.
    pub fn folder(&self) -> Folder {
        match &self.search {
            Some(search) => Query::read(&search.typed, 0, 0).folder,
            None => self.view.folder(),
        }
    }

    // --- Searching ---

    /// Lists what's kept here and has this in it, as it's typed.
    pub fn look_for(&mut self, typed: String, cx: &mut Context<Self>) {
        let known = self.search.as_ref().map_or("", |search| search.typed.as_str());
        if known == typed {
            return;
        }
        self.search = (!typed.trim().is_empty()).then(|| Search { typed, gmail: HashMap::new(), asked: false });
        self.threads.clear();
        self.rows.clear();
        self.listed = false;
        self.forget_selection();
        self.read(cx);
        cx.notify();
    }

    /// Has Gmail look as well: it knows the text of all mail, also of what isn't kept here.
    pub fn search_gmail(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_accounts();
        if let Some(search) = &mut self.search
            && !search.asked
        {
            search.asked = true;
            for at in shown {
                self.held[at].send(Command::Search(search.typed.trim().to_owned()));
            }
            cx.notify();
        }
    }

    pub fn end_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_field.update(cx, |field, cx| field.clear(cx));
        self.look_for(String::new(), cx);
        window.focus(&self.focus, cx);
    }

    pub fn set_filter(&mut self, filter: crate::settings::Filter, cx: &mut Context<Self>) {
        self.settings.filter = filter;
        self.arriving = true;
        self.save_settings(cx);
        self.forget_selection();
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.read(cx);
        cx.notify();
    }

    /// The row of a thread, read when it's about to be drawn.
    pub fn row(&mut self, key: Key) -> Option<ThreadRow> {
        if !self.rows.contains_key(&key) {
            let row = self.held.get(key.0)?.store.rows(self.folder(), &[key.1]).ok()?.pop()?;
            self.rows.insert(key, row);
        }
        self.rows.get(&key).cloned()
    }

    // --- Going places ---

    pub fn go(&mut self, scope: Scope, view: View, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.search_field.update(cx, |field, cx| field.clear(cx));
        }
        self.panel = None;
        if (self.scope, &self.view) != (scope, &view) || self.threads.is_empty() {
            (self.scope, self.view) = (scope, view);
            self.threads.clear();
            self.rows.clear();
            self.listed = false;
            self.arriving = true;
            self.forget_selection();
            self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.read(cx);
        cx.notify();
    }

    pub fn forget_selection(&mut self) {
        self.selected.clear();
        (self.cursor, self.anchor) = (None, None);
        self.mark_read = false;
        self.opened.clear();
    }

    /// Selects one conversation, and opens it.
    pub fn open(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.open_key() != Some(key) {
            self.opened.clear();
            self.reading_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.selected = HashSet::from([key]);
        (self.cursor, self.anchor) = (Some(key), Some(key));
        self.mark_read = true;
        self.scroll_to(key, ScrollStrategy::Nearest);
        self.read(cx);
        cx.notify();
    }

    fn scroll_to(&self, key: Key, strategy: ScrollStrategy) {
        if let Some(at) = self.threads.iter().position(|thread| *thread == key) {
            self.list_scroll.scroll_to_item(at, strategy);
        }
    }

    /// A click on a row: opens it; with Ctrl, selects it as well or not; with Shift, up to it.
    pub fn clicked(&mut self, key: Key, control: bool, shift: bool, cx: &mut Context<Self>) {
        if shift {
            let place = |key: Option<Key>| self.threads.iter().position(|thread| Some(*thread) == key);
            if let (Some(from), Some(to)) = (place(self.anchor.or(self.cursor)), place(Some(key))) {
                self.selected = self.threads[from.min(to)..=from.max(to)].iter().copied().collect();
                self.cursor = Some(key);
                return self.selection_changed(cx);
            }
        }
        if control {
            if !self.selected.remove(&key) {
                self.selected.insert(key);
            }
            (self.cursor, self.anchor) = (Some(key), Some(key));
            return self.selection_changed(cx);
        }
        self.open(key, cx);
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.opened.clear();
        self.mark_read = false;
        self.read(cx);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self.threads.iter().copied().collect();
        self.panel = None;
        self.selection_changed(cx);
    }

    pub fn unselect(&mut self, cx: &mut Context<Self>) {
        self.forget_selection();
        cx.notify();
    }

    pub fn unfold(&mut self, at: usize, cx: &mut Context<Self>) {
        let account = self.open_key().map_or(0, |key| key.0);
        if let Some(opened) = self.opened.get_mut(at) {
            opened.unfolded = !opened.unfolded;
            if opened.unfolded && opened.body.is_none() {
                let msgid = opened.header.msgid;
                self.send(account, Command::Fetch(msgid));
            }
            cx.notify();
        }
    }

    pub fn sort_by(&mut self, by: Column, cx: &mut Context<Self>) {
        let descending = if self.sort.by == by { !self.sort.descending } else { by == Column::Date };
        self.sort = Sort { by, descending };
        self.read(cx);
        cx.notify();
    }

    // --- Doing things ---

    /// Does something to the selected conversations.
    pub fn act(&mut self, verb: Verb, cx: &mut Context<Self>) {
        // In the order they're listed: that's the order it's sent in.
        let keys: Vec<Key> = match self.selected.len() {
            0 => return,
            1 => self.selected.iter().copied().collect(),
            _ => self.threads.iter().copied().filter(|key| self.selected.contains(key)).collect(),
        };
        self.act_on(keys, verb, cx);
    }

    pub fn act_on(&mut self, keys: Vec<Key>, verb: Verb, cx: &mut Context<Self>) {
        self.panel = None;
        if keys.is_empty() || self.busy {
            return;
        }
        let due = if verb.waits() { now() + UNDO.as_secs().cast_signed() } else { 0 };
        let folder = self.folder();
        if keys.len() <= MANY {
            let mut done = Vec::new();
            for account in 0..self.held.len() {
                match act_in(&mut self.held[account].store, account, &keys, folder, &verb, due) {
                    Ok(ids) if ids.is_empty() => {}
                    Ok(ids) => done.push((account, ids)),
                    Err(error) => {
                        cx.show_toast(Toast::new(format!("That couldn't be done: {error}")).kind(ToastKind::Error));
                        break;
                    }
                }
            }
            return self.acted(keys, verb, done, cx);
        }
        // Thousands take seconds: not while the window waits.
        self.busy = true;
        let readers: Vec<_> = self.held.iter().map(|held| held.reader.clone()).collect();
        cx.spawn(async move |this, cx| {
            let (sent, doing) = (keys.clone(), verb.clone());
            let done = cx
                .background_executor()
                .spawn(async move {
                    let mut done = Vec::new();
                    for (account, reader) in readers.iter().enumerate() {
                        let mut store = reader.lock().unwrap_or_else(PoisonError::into_inner);
                        let ids = act_in(&mut store, account, &sent, folder, &doing, due)?;
                        if !ids.is_empty() {
                            done.push((account, ids));
                        }
                    }
                    Ok::<_, wayemail_store::Error>(done)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Ok(done) => this.acted(keys, verb, done, cx),
                    Err(error) => {
                        cx.show_toast(Toast::new(format!("That couldn't be done: {error}")).kind(ToastKind::Error));
                        this.read(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// After something was done here: tells the syncs, offers to undo it, and goes on to the next
    /// conversation if the open one left.
    fn acted(&mut self, keys: Vec<Key>, verb: Verb, done: Vec<(usize, Vec<i64>)>, cx: &mut Context<Self>) {
        if done.is_empty() {
            return;
        }
        for (account, _) in &done {
            self.send(*account, Command::SyncNow);
        }
        self.learn(&keys, &verb);
        if verb.waits() {
            self.offer_undo(verb.done(keys.len()), Undo::Actions(done), cx);
        } else if keys.len() > 1 {
            cx.show_toast(Toast::new(verb.done(keys.len())).kind(ToastKind::Success));
        }
        self.left(&keys, verb.leaves(&self.view), cx);
        if verb == Verb::Unread && keys.len() == 1 && self.open_key() == Some(keys[0]) {
            // Left open it would only be read again.
            self.forget_selection();
        }
        self.read(cx);
        cx.notify();
    }

    /// What the user does with mail says what matters to them. A few at a time do; putting away
    /// thousands at once only says that there were many.
    fn learn(&mut self, keys: &[Key], verb: &Verb) {
        if keys.len() > 20 {
            return;
        }
        for key in keys {
            let unread = self.rows.get(key).is_some_and(|row| row.unread > 0);
            let habit = match verb {
                Verb::Read if self.open_key() == Some(*key) => Habit::Opened,
                Verb::Star => Habit::Starred,
                Verb::Archive if unread => Habit::ArchivedUnread,
                Verb::Delete | Verb::Spam if unread => Habit::Deleted,
                _ => continue,
            };
            let folder = self.folder();
            let Some(held) = self.held.get_mut(key.0) else {
                continue;
            };
            let mine = held.address.clone();
            let from = held.store.messages(folder, key.1).ok().and_then(|messages| Some(messages.last()?.from_address.clone()));
            if let Some(from) = from.filter(|from| !from.is_empty() && !from.eq_ignore_ascii_case(&mine)) {
                held.store.habit(&from, habit).ok();
            }
        }
    }

    /// Takes conversations off the list at once, and goes on to the next.
    fn left(&mut self, keys: &[Key], leave: bool, cx: &mut Context<Self>) {
        for key in keys {
            self.rows.remove(key);
        }
        if !leave {
            return;
        }
        let gone: HashSet<Key> = keys.iter().copied().collect();
        let next = thread::after(&self.threads, &|key| gone.contains(&key));
        let open = self.open_key();
        let left: Vec<Key> = self.threads.iter().copied().filter(|key| !gone.contains(key)).collect();
        self.follow_rows(&left);
        self.threads = left;
        if open.is_some_and(|open| gone.contains(&open)) {
            match next {
                Some(next) => self.open(next, cx),
                None => self.forget_selection(),
            }
        } else if open.is_none() {
            self.forget_selection();
        }
    }

    fn offer_undo(&mut self, text: String, undo: Undo, cx: &mut Context<Self>) {
        self.undo.push(undo.clone());
        let this = cx.entity().downgrade();
        cx.show_toast(Toast::new(text).kind(ToastKind::Success).stays(UNDO).action("Undo", move |_, cx| {
            this.update(cx, |this, cx| this.undo_it(undo.clone(), cx)).ok();
        }));
    }

    /// Undoes the last thing that still can be.
    fn undo_last(&mut self, cx: &mut Context<Self>) {
        if let Some(undo) = self.undo.pop() {
            self.undo_it(undo, cx);
        }
    }

    fn undo_it(&mut self, undo: Undo, cx: &mut Context<Self>) {
        let mut undone = 0;
        match undo {
            Undo::Actions(done) => {
                for (account, ids) in done {
                    if let Some(held) = self.held.get_mut(account) {
                        undone += held.store.undo(&ids).unwrap_or(0);
                    }
                }
            }
            Undo::Snooze(keys) => {
                for (account, thrid) in keys {
                    if let Some(held) = self.held.get_mut(account) {
                        undone += usize::from(held.store.snooze(thrid, None).is_ok());
                    }
                }
            }
        }
        let toast = match undone {
            0 => Toast::new("It's too late to undo that").kind(ToastKind::Info),
            _ => Toast::new("Undone").kind(ToastKind::Success),
        };
        cx.show_toast(toast);
        self.read(cx);
        cx.notify();
    }

    /// Takes the selected conversations out of the inbox until then.
    pub fn snooze(&mut self, until: i64, shown: &str, cx: &mut Context<Self>) {
        self.panel = None;
        let keys: Vec<Key> = self.selected.iter().copied().collect();
        for (account, thrid) in &keys {
            if let Some(held) = self.held.get_mut(*account)
                && let Err(error) = held.store.snooze(*thrid, Some(until))
            {
                cx.show_toast(Toast::new(format!("That couldn't be done: {error}")).kind(ToastKind::Error));
                return;
            }
        }
        self.offer_undo(format!("Snoozed until {shown}"), Undo::Snooze(keys.clone()), cx);
        self.left(&keys, self.view == View::Inbox, cx);
        self.read(cx);
        cx.notify();
    }

    /// Star or unstar: whichever isn't so yet.
    pub fn toggle_star(&mut self, key: Key, cx: &mut Context<Self>) {
        let starred = self.row(key).is_some_and(|row| row.starred);
        self.act_on(vec![key], if starred { Verb::Unstar } else { Verb::Star }, cx);
    }

    /// Whether any of the selected conversations is so.
    pub fn any_selected(&mut self, is: impl Fn(&ThreadRow) -> bool) -> bool {
        // A few tell enough: thousands may be selected.
        let keys: Vec<Key> = self.selected.iter().copied().take(50).collect();
        keys.into_iter().any(|key| self.row(key).is_some_and(|row| is(&row)))
    }

    /// Goes up or down the list.
    fn step(&mut self, by: isize, shift: bool, cx: &mut Context<Self>) {
        let at = self.cursor.and_then(|key| self.threads.iter().position(|thread| *thread == key));
        let next = match at {
            Some(at) => at.saturating_add_signed(by).min(self.threads.len().saturating_sub(1)),
            None => 0,
        };
        let Some(&key) = self.threads.get(next) else {
            return;
        };
        if shift {
            self.clicked(key, false, true, cx);
            self.scroll_to(key, ScrollStrategy::Nearest);
        } else if self.open_key() != Some(key) {
            self.open(key, cx);
        }
    }

    pub fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What's typed in a field of a panel is that field's.
        if !self.focus.is_focused(window) {
            if event.keystroke.key == "escape" {
                if self.search.is_some() {
                    return self.end_search(window, cx);
                }
                window.focus(&self.focus, cx);
                self.panel = None;
                cx.notify();
            }
            return;
        }
        let keys = &event.keystroke.modifiers;
        let typed = event.keystroke.key_char.as_deref();
        let key = event.keystroke.key.as_str();
        // A key held down goes on through the list, but does things only once: each of these
        // selects the next conversation, and held they'd go through the whole inbox.
        if event.is_held && !matches!(key, "j" | "k" | "up" | "down") {
            return;
        }
        if keys.control && keys.alt {
            match key {
                "=" | "+" => self.zoom_messages(1, cx),
                "-" => self.zoom_messages(-1, cx),
                "0" => self.zoom_messages(0, cx),
                _ => {}
            }
            return;
        }
        if keys.control {
            match key {
                "=" | "+" => self.zoom(1, window, cx),
                "-" => self.zoom(-1, window, cx),
                "0" => self.zoom(0, window, cx),
                "a" => self.select_all(cx),
                "z" => self.undo_last(cx),
                "r" => self.refresh(cx),
                "f" => self.search_field.update(cx, |field, cx| field.focus(window, cx)),
                "n" => self.write(vec![], String::new(), cx),
                _ => {}
            }
            return;
        }
        if keys.alt || keys.platform || !matches!(self.stage, Stage::Mail) {
            return;
        }
        match (typed, key) {
            (Some("#"), _) | (_, "delete") => self.act(Verb::Delete, cx),
            (Some("!"), _) => self.act(Verb::Spam, cx),
            (Some("/"), _) => {
                self.search_field.update(cx, |field, cx| field.focus(window, cx));
                cx.stop_propagation();
            }
            (Some("I"), _) => self.act(Verb::Read, cx),
            (Some("U"), _) => self.act(Verb::Unread, cx),
            (_, "e") => self.act(Verb::Archive, cx),
            (_, "s") => {
                let starred = self.any_selected(|row| row.starred);
                self.act(if starred { Verb::Unstar } else { Verb::Star }, cx);
            }
            (_, "z") => self.undo_last(cx),
            (_, "c") => self.write(vec![], String::new(), cx),
            (_, "r") => self.answer_last(Answer::Sender, cx),
            (_, "a") => self.answer_last(Answer::All, cx),
            (_, "f") => self.answer_last(Answer::Forward, cx),
            (_, "l") if !self.selected.is_empty() => self.toggle_panel(Panel::Labels, cx),
            (_, "b") if !self.selected.is_empty() => self.toggle_panel(Panel::Snooze, cx),
            (_, "x") => {
                if let Some(cursor) = self.cursor {
                    self.clicked(cursor, true, false, cx);
                }
            }
            (_, "j" | "down") => self.step(1, keys.shift, cx),
            (_, "k" | "up") => self.step(-1, keys.shift, cx),
            // Opens the first one if none is.
            (_, "o" | "enter") => match self.cursor {
                Some(key) => self.open(key, cx),
                None => self.step(0, false, cx),
            },
            (_, "f5") => self.refresh(cx),
            (_, "escape") if self.panel.is_some() => self.toggle_panel(Panel::Settings, cx),
            (_, "escape") if self.selected.is_empty() && self.search.is_some() => self.end_search(window, cx),
            (_, "escape") => self.unselect(cx),
            _ => {}
        }
    }

    pub fn answer_last(&mut self, how: Answer, cx: &mut Context<Self>) {
        if let Some(last) = self.opened.len().checked_sub(1) {
            self.answer(last, how, cx);
        }
    }

    /// The whole window one step bigger or smaller, or back to its size (`by` 0), as Wayplorer's.
    pub fn zoom(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.zoom = zoomed(self.settings.zoom, by);
        self.save_settings(cx);
        window.set_zoom(self.settings.zoom, cx);
        cx.notify();
    }

    /// Messages one step bigger or smaller, or back to their size, and nothing else.
    pub fn zoom_messages(&mut self, by: i32, cx: &mut Context<Self>) {
        let new = zoomed(self.settings.message_zoom, by);
        let grown = new / self.settings.message_zoom;
        if (grown - 1.).abs() < 0.001 {
            return;
        }
        self.settings.message_zoom = new;
        // About what was at the top is still there.
        let at = self.reading_scroll.offset();
        self.reading_scroll.set_offset(point(at.x, at.y * grown));
        self.save_settings(cx);
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        for held in &self.held {
            held.send(Command::SyncNow);
        }
        self.read(cx);
    }

    /// Opens a panel, or closes whichever is open.
    pub fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let just = self.closed.take().is_some_and(|(closed, at)| closed == panel && at.elapsed() < Duration::from_millis(400));
        self.panel = if self.panel.is_some() || just { None } else { Some(panel) };
        self.editing = None;
        cx.notify();
    }

    /// A click outside the panel.
    pub fn close_panel(&mut self) {
        self.closed = self.panel.take().map(|panel| (panel, Instant::now()));
    }

    pub fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.settings.layout = layout;
        self.save_settings(cx);
        // Rows are of another height, so the place in the list is found again.
        if let Some(key) = self.cursor {
            self.scroll_to(key, ScrollStrategy::Center);
        }
        self.read(cx);
        cx.notify();
    }

    // --- Resizing ---

    /// How wide the sidebar and the list are, leaving room to read beside them.
    pub fn sidebar_width(&self) -> f32 {
        match self.settings.layout {
            Layout::SlimSidebar => 52.,
            _ => self.settings.sidebar_width.min(self.width * 0.4),
        }
    }

    pub fn list_width(&self) -> f32 {
        let room = self.width - self.sidebar_width() - 2. * EDGE;
        self.settings.list_width.min(room - 240.).max(160.)
    }

    fn start_resize(&mut self, what: Resize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.resizing = Some(match what {
            Resize::Sidebar => (what, f32::from(event.position.x), self.sidebar_width()),
            Resize::List => (what, f32::from(event.position.x), self.list_width()),
            Resize::Height => (what, f32::from(event.position.y), self.settings.list_height * self.panes_height()),
        });
        cx.stop_propagation();
        cx.notify();
    }

    fn panes_height(&self) -> f32 {
        (self.height - 38.).max(1.)
    }

    fn resize(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((what, from, size)) = self.resizing else {
            return;
        };
        // The button let go outside the window, where its release never reaches us.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.end_resize(cx);
        }
        let to = match what {
            Resize::Height => f32::from(event.position.y),
            _ => f32::from(event.position.x),
        };
        let new = size + to - from;
        match what {
            Resize::Sidebar => self.settings.sidebar_width = new.clamp(settings::SIDEBAR.0, settings::SIDEBAR.1),
            Resize::List => self.settings.list_width = new.clamp(settings::LIST.0, settings::LIST.1),
            Resize::Height => self.settings.list_height = (new / self.panes_height()).clamp(0.15, 0.85),
        }
        cx.notify();
    }

    fn end_resize(&mut self, cx: &mut Context<Self>) {
        if self.resizing.take().is_some() {
            self.save_settings(cx);
            cx.notify();
        }
    }

    /// The strip between two panes, dragged to resize them. A double click puts it back.
    fn edge(&self, what: Resize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (accent, line) = (theme.accent, theme.separator);
        let dragging = self.resizing.is_some_and(|(resizing, ..)| resizing == what);
        // The sidebar has a color of its own: no line is needed there.
        let still = if what == Resize::Sidebar { clear(accent) } else { line };
        let (id, group) = match what {
            Resize::Sidebar => ("sidebar-edge", "sidebar-edge-group"),
            Resize::List => ("list-edge", "list-edge-group"),
            Resize::Height => ("height-edge", "height-edge-group"),
        };
        let flat = what == Resize::Height;
        div()
            .id(id)
            .flex_none()
            .flex()
            .justify_center()
            .group(group)
            .map(|this| if flat { this.h(px(EDGE)).w_full().flex_col().cursor_row_resize() } else { this.w(px(EDGE)).h_full().cursor_col_resize() })
            .child(
                div()
                    .map(|this| if flat { this.h(px(1.)).w_full() } else { this.w(px(1.)).h_full() })
                    .bg(if dragging { accent } else { still })
                    .group_hover_style(group, move |style| style.bg(accent))
                    .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        let new = Settings::default();
                        match what {
                            Resize::Sidebar => this.settings.sidebar_width = new.sidebar_width,
                            Resize::List => this.settings.list_width = new.list_width,
                            Resize::Height => this.settings.list_height = new.list_height,
                        }
                        this.save_settings(cx);
                        return cx.notify();
                    }
                    this.start_resize(what, event, cx);
                }),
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

/// The next size up or down, or the first one.
fn zoomed(now: f32, by: i32) -> f32 {
    let at = ZOOMS.iter().position(|zoom| (zoom - now).abs() < 0.01).unwrap_or(3) as i32;
    if by == 0 { 1. } else { ZOOMS[(at + by).clamp(0, ZOOMS.len() as i32 - 1) as usize] }
}

/// Who a message is from, by name if there's one.
fn sender(header: &Header) -> &str {
    if header.from_name.trim().is_empty() { &header.from_address } else { &header.from_name }
}

/// Does something to those of the threads that are in one account.
fn act_in(store: &mut Store, account: usize, keys: &[Key], folder: Folder, verb: &Verb, due: i64) -> wayemail_store::Result<Vec<i64>> {
    let mut actions = Vec::new();
    for (_, thrid) in keys.iter().filter(|key| key.0 == account) {
        actions.extend(thread::actions(&store.messages(folder, *thrid)?, verb));
    }
    // The same kind one after another, so that they're sent as few commands.
    store.act(&actions, due)
}

fn read_thread(
    store: &Store,
    folder: Folder,
    thrid: u64,
    kept: &HashMap<u64, Arc<Body>>,
) -> wayemail_store::Result<Vec<ReadMessage>> {
    let mut messages = Vec::new();
    for header in store.messages(folder, thrid)? {
        let body = match kept.get(&header.msgid) {
            Some(body) => Some(body.clone()),
            None => store.body(header.msgid)?.map(|raw| Arc::new(Body::read(&raw))),
        };
        let lacks_body = body.is_none() && store.lacks_body(header.msgid)?;
        let known = store.wrote_to(&header.from_address)?;
        messages.push((header, body, lacks_body, known));
    }
    Ok(messages)
}

/// Puts several accounts' lists together, in one order.
fn merge(mut lists: Vec<(usize, Vec<Place>)>, sort: Sort) -> Vec<Key> {
    if lists.len() == 1 {
        let (account, list) = lists.remove(0);
        return list.into_iter().map(|place| (account, place.thrid)).collect();
    }
    let mut all: Vec<(usize, Place)> =
        lists.into_iter().flat_map(|(account, list)| list.into_iter().map(move |place| (account, place))).collect();
    if sort.by != Column::Date {
        for (_, place) in &mut all {
            place.text = place.text.to_lowercase();
        }
    }
    // Stable, and each list is in order already.
    all.sort_by(|(_, one), (_, other)| {
        let order = one.text.cmp(&other.text);
        let order = if sort.by == Column::Date { one.date.cmp(&other.date) } else { order };
        if sort.descending { order.reverse() } else { order }
    });
    all.into_iter().map(|(account, place)| (account, place.thrid)).collect()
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
        if self.panel != self.panel_since.0 {
            self.panel_since = (self.panel.clone(), Instant::now());
        }
        let theme = cx.theme();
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
        let list = self.list(cx).into_any_element();
        let reading = self.reading(window, cx).into_any_element();
        let panes = div().flex_1().min_w_0().min_h_0().flex().bg(theme.content).overflow_hidden();
        let panes = if below {
            let height = self.settings.list_height * self.panes_height();
            panes
                .flex_col()
                .child(div().flex_none().h(px(height)).child(list))
                .child(self.edge(Resize::Height, cx))
        } else {
            panes
                .child(div().flex_none().w(px(self.list_width())).h_full().child(list))
                .child(self.edge(Resize::List, cx))
        }
        .child(div().flex_1().min_w_0().min_h_0().child(reading));
        let slim = self.settings.layout == Layout::SlimSidebar;
        root.when(self.resizing.is_some(), |this| {
            this.map(|this| if below && matches!(self.resizing, Some((Resize::Height, ..))) { this.cursor_row_resize() } else { this.cursor_col_resize() })
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| this.resize(event, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_resize(cx)))
        })
        .child(self.toolbar(cx))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(sidebar)
                .when(!slim, |this| this.child(self.edge(Resize::Sidebar, cx)))
                .child(panes),
        )
        .children(self.menu_view(cx))
        .children(self.removing_alert(cx))
        .children(self.leaving_alert(cx))
        .child(toasts().placement(ToastPlacement::Bottom))
    }
}

/// The window, if it's open.
fn shown(cx: &App) -> Option<waykit::WindowHandle<Mail>> {
    cx.windows().into_iter().find_map(|window| window.downcast::<Mail>())
}

/// Brings the window forward, or opens it.
pub fn come_forward(mail: &Entity<Mail>, token: &str, cx: &mut App) {
    let Some(shown) = shown(cx) else {
        return open(mail, cx);
    };
    shown
        .update(cx, |_, window, _| {
            if token.is_empty() || !window.activate_with_token(token) {
                window.activate();
            }
        })
        .ok();
}

pub fn open(mail: &Entity<Mail>, cx: &mut App) {
    use waykit::{Bounds, WindowBounds, WindowOptions, size};
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("wayemail".into()),
        ..Default::default()
    };
    let shown = mail.clone();
    let opened = cx.open_window(options, move |window, cx| {
        let (zoom, focus) = (shown.read(cx).settings.zoom, shown.read(cx).focus.clone());
        if (zoom - 1.).abs() > 0.001 {
            window.set_zoom(zoom, cx);
        }
        window.focus(&focus, cx);
        shown
    });
    if let Err(error) = opened {
        eprintln!("wayemail: the window couldn't be opened: {error}");
        cx.quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_lists_are_put_together_in_order() {
        let list = |places: &[(u64, i64, &str)]| -> Vec<Place> {
            places.iter().map(|(thrid, date, text)| Place { thrid: *thrid, date: *date, text: (*text).into() }).collect()
        };
        let by_date = || vec![(0, list(&[(1, 90, ""), (2, 10, "")])), (1, list(&[(1, 50, "")]))];
        assert_eq!(merge(by_date(), Sort::default()), [(0, 1), (1, 1), (0, 2)]);
        let by_name = vec![(0, list(&[(1, 0, "Ann"), (2, 0, "cy")])), (1, list(&[(3, 0, "bob")]))];
        assert_eq!(merge(by_name, Sort { by: Column::From, descending: false }), [(0, 1), (1, 3), (0, 2)]);
        assert_eq!(merge(vec![], Sort::default()), []);
    }
}
