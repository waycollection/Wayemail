//! Wayemail: Gmail, natively.

mod attached;
mod composer;
#[cfg(debug_assertions)]
mod demo;
mod fonts;
mod format;
mod held;
mod html_view;
mod icons;
mod list;
mod once;
mod panel;
mod pictures;
mod places;
mod reading;
mod settings;
mod sidebar;
mod thread;
mod tip;
mod toolbar;
mod window;

use std::path::PathBuf;
use waykit::{App, QuitMode, Theme, application, prelude::*};

fn main() {
    keep_crashes();
    keep_shaders();
    let argument = std::env::args().nth(1);
    if argument.as_deref() == Some("--sync-once") {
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
    application().with_quit_mode(QuitMode::LastWindowClosed).run(move |cx: &mut App| {
        // The same theme and fonts as Wayplorer.
        Theme::black().apply(cx);
        cx.text_system().set_default_family(Some(fonts::TEXT.into()));
        let mail = cx.new(|cx| window::Mail::new(demo, cx));
        window::open(&mail, cx);
    });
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
