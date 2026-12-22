//! Where Wayemail keeps things.

use std::{
    fs::{File, TryLockError},
    io,
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
};

fn base(variable: &str, otherwise: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(otherwise))
        .join("wayemail")
}

/// Google's file for an app of one's own.
pub fn client_file() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("google-client.json")
}

pub fn settings() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("settings.toml")
}

pub fn crash_log() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache").join("crash.log")
}

/// Has the mail here to itself for as long as what it gives is kept, or nothing if another
/// Wayemail has it: two would each send what's on its way out.
pub fn hold() -> io::Result<Option<File>> {
    hold_in(&base("XDG_DATA_HOME", ".local/share"))
}

fn hold_in(folder: &Path) -> io::Result<Option<File>> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let file = File::options().create(true).truncate(false).write(true).open(folder.join("lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// What can be made or got again.
pub fn cache(what: &str) -> PathBuf {
    base("XDG_CACHE_HOME", ".cache").join(what)
}

/// What starts Wayemail with the session, when it's to.
fn autostart() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    config.unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config")).join("autostart/wayemail.desktop")
}

pub fn starts_with_session() -> bool {
    autostart().exists()
}

/// Has Wayemail start with the session, without a window, or not.
pub fn start_with_session(on: bool) -> io::Result<()> {
    let file = autostart();
    if !on {
        return std::fs::remove_file(file);
    }
    let program = std::env::current_exe()?;
    // Quoted as desktop files have it.
    let program = program.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$").replace('%', "%%");
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(
        file,
        format!("[Desktop Entry]\nType=Application\nName=Wayemail\nComment=Gets your mail in the background\nExec=\"{program}\" --background\nIcon=wayemail\nTerminal=false\n"),
    )
}

/// The model that sums up mail.
pub fn model() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share").join("model")
}

/// Files on their way out with a forwarded message.
pub fn outgoing() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share").join("outgoing")
}

/// What the graphics driver made of the window's shaders.
pub fn shaders() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache").join("shaders")
}

/// An account's mail, in a folder only its owner can look into.
pub fn mail(address: &str) -> io::Result<PathBuf> {
    let folder = base("XDG_DATA_HOME", ".local/share");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    Ok(mail_in(&folder, address))
}

fn mail_in(folder: &Path, address: &str) -> PathBuf {
    // An address may have a slash in it, and a file name may not.
    folder.join(format!("{}.db", address.replace('/', "%2F")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_at_a_time_has_the_mail() {
        let folder = tempfile::tempdir().unwrap();
        let first = hold_in(folder.path()).unwrap();
        assert!(first.is_some());
        assert!(hold_in(folder.path()).unwrap().is_none());
        drop(first);
        assert!(hold_in(folder.path()).unwrap().is_some());
    }

    #[test]
    fn an_address_never_leaves_the_folder() {
        let folder = Path::new("/data/wayemail");
        assert_eq!(mail_in(folder, "me@gmail.com"), folder.join("me@gmail.com.db"));
        assert_eq!(mail_in(folder, "../../x@gmail.com").parent(), Some(folder));
    }
}
