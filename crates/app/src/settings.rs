//! What the user chose, in `~/.config/wayemail/settings.toml`.

use std::path::Path;

/// How the window is arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    ThreePanes,
    ReadingBelow,
    SlimSidebar,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::ThreePanes, Self::ReadingBelow, Self::SlimSidebar];

    fn key(self) -> &'static str {
        match self {
            Self::ThreePanes => "three-panes",
            Self::ReadingBelow => "reading-below",
            Self::SlimSidebar => "slim-sidebar",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ThreePanes => "Three panes",
            Self::ReadingBelow => "Reading below",
            Self::SlimSidebar => "Slim sidebar",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub layout: Layout,
    /// The address signed in to.
    pub account: Option<String>,
}

impl Settings {
    /// Reads what can be read; the rest is as it is at first.
    pub fn read(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let table: toml::Table = text.parse().unwrap_or_default();
        let text = |key: &str| table.get(key).and_then(toml::Value::as_str);
        let layout = text("layout");
        Self {
            layout: Layout::ALL.into_iter().find(|known| layout == Some(known.key())).unwrap_or_default(),
            account: text("account").map(str::to_owned),
        }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let mut table = toml::Table::new();
        table.insert("layout".into(), self.layout.key().into());
        if let Some(account) = &self.account {
            table.insert("account".into(), account.as_str().into());
        }
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // In one go: never half a file.
        let new = file.with_extension("toml.new");
        std::fs::write(&new, table.to_string())?;
        std::fs::rename(new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Settings {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.toml");
        std::fs::write(&file, text).unwrap();
        Settings::read(&file)
    }

    #[test]
    fn layout_defaults_to_three_panes() {
        assert_eq!(Settings::read(Path::new("/nowhere/settings.toml")).layout, Layout::ThreePanes);
        assert_eq!(read("").layout, Layout::ThreePanes);
        assert_eq!(read("this isn't toml = = ").layout, Layout::ThreePanes);
    }

    /// Settings from a later version, or edited by hand: what's known of them is kept.
    #[test]
    fn an_unknown_layout_is_the_default() {
        let settings = read("layout = \"spiral\"\naccount = \"me@gmail.com\"\nnew = 1\n");
        assert_eq!(settings.layout, Layout::ThreePanes);
        assert_eq!(settings.account.as_deref(), Some("me@gmail.com"));
    }

    #[test]
    fn settings_round_trip() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("not/yet/settings.toml");
        for (layout, name) in [
            (Layout::ThreePanes, "three-panes"),
            (Layout::ReadingBelow, "reading-below"),
            (Layout::SlimSidebar, "slim-sidebar"),
        ] {
            let settings = Settings { layout, account: Some("me@gmail.com".into()) };
            settings.save(&file).unwrap();
            assert!(std::fs::read_to_string(&file).unwrap().contains(&format!("layout = \"{name}\"")));
            assert_eq!(Settings::read(&file), settings);
        }
    }
}
