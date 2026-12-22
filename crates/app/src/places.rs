//! Where Wayemail keeps things.

use std::{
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

/// What can be made or got again.
pub fn cache(what: &str) -> PathBuf {
    base("XDG_CACHE_HOME", ".cache").join(what)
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
    fn an_address_never_leaves_the_folder() {
        let folder = Path::new("/data/wayemail");
        assert_eq!(mail_in(folder, "me@gmail.com"), folder.join("me@gmail.com.db"));
        assert_eq!(mail_in(folder, "../../x@gmail.com").parent(), Some(folder));
    }
}
