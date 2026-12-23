//! Wayemail: Gmail, natively.

mod attached;
mod bus;
mod composer;
#[cfg(debug_assertions)]
mod demo;
mod fonts;
mod format;
mod held;
mod html_view;
mod icons;
mod list;
mod motion;
mod once;
mod outbox;
mod panel;
mod pictures;
mod places;
mod reading;
mod settings;
mod sidebar;
mod summaries;
mod thread;
mod tip;
mod toolbar;
mod window;

use std::{path::PathBuf, sync::mpsc, time::Duration};
use waykit::{App, QuitMode, Theme, application, prelude::*};

/// Has the mail to itself, or says why it can't.
fn hold() -> Option<std::fs::File> {
    match places::hold() {
        Ok(Some(held)) => return Some(held),
        Ok(None) => eprintln!("wayemail: another Wayemail is running"),
        Err(error) => eprintln!("wayemail: the folder for mail can't be used: {error}"),
    }
    None
}

fn main() {
    keep_crashes();
    keep_shaders();
    summaries::leave_room();
    let argument = std::env::args().nth(1);
    if argument.as_deref() == Some("--sync-once") {
        let Some(_held) = hold() else {
            std::process::exit(1);
        };
        if let Err(error) = once::run() {
            eprintln!("wayemail: {error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(debug_assertions)]
    let demo: Option<Vec<(String, PathBuf)>> = (argument.as_deref() == Some("--demo")).then(demo::stores);
    #[cfg(not(debug_assertions))]
    let demo: Option<Vec<(String, PathBuf)>> = None;
    // Started with the session, it only shows a window once asked.
    let hidden = argument.as_deref() == Some("--background");
    let address = argument.filter(|argument| argument.starts_with("mailto:")).unwrap_or_default();

    let (asks, asked) = mpsc::channel();
    let bus = if demo.is_some() {
        None
    } else {
        match bus::start(asks.clone()) {
            Ok(bus) => bus,
            Err(bus::Taken) => {
                // The one that's running does it.
                if !hidden && let Err(error) = bus::forward(&address) {
                    eprintln!("wayemail: the running Wayemail couldn't be reached: {error}");
                }
                return;
            }
        }
    };
    // Without a bus, two would know nothing of each other.
    let held = if demo.is_none() { hold() } else { None };
    if demo.is_none() && held.is_none() {
        std::process::exit(1);
    }
    if !address.is_empty() {
        asks.send(bus::Asked::Write { address: address.clone(), token: bus::token() }).ok();
    }
    std::thread::spawn(pictures::tidy);

    application().with_quit_mode(QuitMode::Explicit).run(move |cx: &mut App| {
        // The same theme and fonts as Wayplorer. Black, unless the user chose another for all apps.
        Theme::follow_settings(Theme::black(), cx);
        cx.text_system().set_default_family(Some(fonts::TEXT.into()));
        let mail = cx.new(|cx| window::Mail::new(demo, cx));
        mail.update(cx, |mail, _| mail.bus = bus);
        cx.on_window_closed({
            let mail = mail.clone();
            move |cx, _| {
                // Closed for good, unless it goes on getting mail.
                if !cx.windows().is_empty() || mail.read(cx).goes_on() {
                    return;
                }
                let mail = mail.clone();
                cx.spawn(async move |cx| {
                    // What was just sent, archived or deleted is still to go.
                    for _ in 0..90 {
                        if !cx.update(|cx| mail.read(cx).is_sending()) {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                    }
                    cx.update(|cx| {
                        if cx.windows().is_empty() {
                            cx.quit();
                        }
                    });
                })
                .detach();
            }
        })
        .detach();
        cx.spawn({
            let mail = mail.clone();
            async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(60)).await;
                    let waiting: Vec<bus::Asked> = asked.try_iter().collect();
                    for one in waiting {
                        cx.update(|cx| {
                            if mail.update(cx, |mail, cx| mail.asked(&one, cx)) {
                                let (bus::Asked::Show { token } | bus::Asked::Write { token, .. } | bus::Asked::About { token, .. }) = &one;
                                window::come_forward(&mail, token, cx);
                            }
                        });
                    }
                }
            }
        })
        .detach();
        // For a picture of the composer: it alone, as an answer to the first conversation.
        #[cfg(debug_assertions)]
        if std::env::var("WAYEMAIL_SHOW").is_ok_and(|show| show.contains("composer")) {
            return cx
                .spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    cx.update(|cx| mail.update(cx, |mail, cx| mail.answer_last(composer::Answer::All, cx)));
                })
                .detach();
        }
        if !hidden && address.is_empty() {
            window::open(&mail, cx);
        }
    });
    drop(held);
}

/// Gives NVIDIA's driver a folder of Wayemail's own for compiled shaders. The one all apps share
/// stops taking new ones when it's full (1 GB), and then the window takes 4 seconds to open every
/// time rather than a quarter of one.
fn keep_shaders() {
    const VARIABLE: &str = "__GL_SHADER_DISK_CACHE_PATH";
    let folder = places::shaders();
    if std::env::var_os(VARIABLE).is_none() && std::fs::create_dir_all(&folder).is_ok() {
        // SAFETY: the first thing `main` does, before there's another thread to read the
        // environment meanwhile.
        unsafe { std::env::set_var(VARIABLE, folder) };
    }
}

/// Writes every crash, with where it happened, to `~/.cache/wayemail/crash.log`, as well as the
/// terminal. It stays on this computer.
fn keep_crashes() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write as _;
        let backtrace = std::backtrace::Backtrace::force_capture();
        eprintln!("{info}\n{backtrace}");
        let file = places::crash_log();
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).ok();
        }
        if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            writeln!(log, "{}  {info}\n{backtrace}\n", jiff::Zoned::now()).ok();
        }
    }));
}
