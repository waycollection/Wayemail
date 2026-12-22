//! What came with a message: opened, saved, and dragged out.

use crate::{places, window::Mail};
use mail_parser::MessageParser;
use std::{
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};
use waykit::{
    ActiveTheme as _, App, Context, Entity, IntoElement, Pixels, Point, Render, SharedString, WeakEntity, Window,
    components::{ShowToast as _, Toast, ToastKind},
    div,
    prelude::*,
    px,
};

/// A name that's only a name: nothing in a message says where on this computer it goes.
fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|letter| if letter == '/' || letter == '\\' || letter.is_control() { '_' } else { letter })
        // Names that read as another than they are.
        .filter(|letter| !matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}'))
        .collect();
    let name = name.trim().trim_start_matches('.').trim();
    let mut end = name.len().min(180);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    if name.is_empty() { "attachment".into() } else { name[..end].into() }
}

/// A message's attachments, in the order the window lists them.
fn read(raw: &[u8]) -> Vec<(String, Vec<u8>)> {
    let Some(message) = MessageParser::default().parse(raw) else {
        return vec![];
    };
    message
        .attachments()
        .filter(|part| !(part.content_id().is_some() && part.content_disposition().is_none_or(|how| how.is_inline())))
        .map(|part| (safe_name(part.attachment_name().unwrap_or("attachment")), part.decoded().into_owned()))
        .collect()
}

/// Writes a file only its owner can read, and that nobody can run.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?.write_all(bytes)
}

/// Keeps all of them in a folder of their own under `folder`.
pub fn keep_all(raw: &[u8], folder: &Path) -> Vec<PathBuf> {
    let folder = folder.join(format!("{:x}", wayemail_sync::now() as u64 ^ raw.len() as u64));
    let mut kept: Vec<PathBuf> = Vec::new();
    for (at, (name, bytes)) in read(raw).into_iter().enumerate() {
        let mut path = folder.join(&name);
        if kept.contains(&path) {
            path = folder.join(format!("{at} {name}"));
        }
        if write(&path, &bytes).is_ok() {
            kept.push(path);
        }
    }
    kept
}

/// Deletes files that were kept to go out with a message no account has any more. `written` is
/// what's in drafts and the outbox. New ones may be in a message that's only being begun.
pub fn tidy(folder: &Path, written: &[String], newer: Duration) {
    for kept in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = kept.file_name().to_string_lossy().into_owned();
        let new = kept.metadata().and_then(|about| about.modified()).is_ok_and(|then| then.elapsed().is_ok_and(|age| age < newer));
        if !new && !written.iter().any(|content| content.contains(&format!("/{name}/"))) {
            std::fs::remove_dir_all(kept.path()).ok();
        }
    }
}

/// What's to be done with one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Open,
    Save,
}

/// An attachment on its way to another app.
#[derive(Clone)]
pub struct Dragged {
    pub name: SharedString,
    pub mail: WeakEntity<Mail>,
    /// The account, the message, and which of its attachments.
    pub of: (usize, u64, usize),
}

impl Dragged {
    /// It as a file, made now.
    pub fn file(&self, cx: &App) -> Option<PathBuf> {
        let (account, msgid, at) = self.of;
        self.mail.upgrade()?.read(cx).attachment_file(account, msgid, at)
    }

    /// What's seen of it on the way.
    pub fn chip(name: SharedString, at: Point<Pixels>, cx: &mut App) -> Entity<Chip> {
        cx.new(|_| Chip { name, at })
    }
}

/// Its name, held at the pointer wherever it was taken hold of, as Wayplorer's.
pub struct Chip {
    name: SharedString,
    at: Point<Pixels>,
}

impl Render for Chip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pl(self.at.x + px(10.)).pt(self.at.y + px(6.)).child(
            div()
                .px_2p5()
                .py_1()
                .rounded(px(8.))
                .rounded_smoothing(1.)
                .bg(theme.raised)
                .border_1()
                .border_color(theme.separator)
                .text_size(px(12.))
                .text_color(theme.label)
                .child(self.name.clone()),
        )
    }
}

impl Mail {
    fn attachment(&self, account: usize, msgid: u64, at: usize) -> Option<(String, Vec<u8>)> {
        let raw = self.held.get(account)?.store.body(msgid).ok()??;
        read(&raw).into_iter().nth(at)
    }

    /// Where an attachment is as a file, to be opened or dragged: made if it isn't there yet.
    pub fn attachment_file(&self, account: usize, msgid: u64, at: usize) -> Option<PathBuf> {
        let (name, bytes) = self.attachment(account, msgid, at)?;
        let path = places::cache("opened").join(format!("{msgid:x}-{at}")).join(name);
        write(&path, &bytes).ok()?;
        Some(path)
    }

    pub fn attachment_do(&mut self, account: usize, msgid: u64, at: usize, what: Do, cx: &mut Context<Self>) {
        let problem = |why: String, cx: &mut Context<Self>| cx.show_toast(Toast::new(why).kind(ToastKind::Error));
        if what == Do::Open {
            let Some(path) = self.attachment_file(account, msgid, at) else {
                return problem("The attachment can't be read".into(), cx);
            };
            // With whichever app the user has for it, never run.
            if let Err(error) = std::process::Command::new("xdg-open").arg(&path).stdin(std::process::Stdio::null()).spawn() {
                problem(format!("It couldn't be opened: {error}"), cx);
            }
            return;
        }
        let Some((name, bytes)) = self.attachment(account, msgid, at) else {
            return problem("The attachment can't be read".into(), cx);
        };
        let folder = std::env::home_dir().map(|home| home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or_default();
        let picked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let saved = write(&path, &bytes);
            cx.update(|cx| match saved {
                Ok(()) => {
                    cx.show_toast(Toast::new(format!("Saved {name}")).kind(ToastKind::Success).stays(Duration::from_secs(6)).action(
                        "Show in folder",
                        move |_, cx| cx.reveal_path(&path),
                    ));
                }
                Err(error) => cx.show_toast(Toast::new(format!("It couldn't be saved: {error}")).kind(ToastKind::Error)),
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_messages_that_went_out_are_deleted() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a1", "b2"] {
            write(&folder.path().join(name).join("x.pdf"), b"x").unwrap();
        }
        let written = [format!("{{\"file\":\"{}/a1/x.pdf\"}}", folder.path().display())];
        tidy(folder.path(), &[], Duration::from_secs(600));
        assert!(folder.path().join("b2").exists(), "still new");
        tidy(folder.path(), &written, Duration::ZERO);
        assert!(folder.path().join("a1/x.pdf").exists() && !folder.path().join("b2").exists());
    }

    #[test]
    fn names_stay_in_their_folder() {
        assert_eq!(safe_name("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_name("a/b\\c\n.pdf"), "a_b_c_.pdf");
        assert_eq!(safe_name(".."), "attachment");
        assert_eq!(safe_name("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(safe_name(&"é".repeat(300)).len(), 180);
        for name in ["../x", "/etc/passwd", "", "a/../b"] {
            assert_eq!(Path::new("/f").join(safe_name(name)).parent(), Some(Path::new("/f")));
        }
    }

    #[test]
    fn two_of_one_name_are_both_kept() {
        let part = "--b\r\nContent-Type: text/plain; name=a.txt\r\nContent-Disposition: attachment\r\n\r\nx\r\n";
        let raw = format!("MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n{part}{part}--b--\r\n");
        let folder = tempfile::tempdir().unwrap();
        let kept = keep_all(raw.as_bytes(), folder.path());
        assert_eq!(kept.len(), 2);
        assert_ne!(kept[0], kept[1]);
        assert!(kept.iter().all(|path| std::fs::read(path).unwrap().starts_with(b"x")));
    }
}
