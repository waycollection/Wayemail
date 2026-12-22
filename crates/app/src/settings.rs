//! What the user chose, in `~/.config/wayemail/settings.toml`.

use std::path::Path;
use toml::{Table, Value};

/// A choice of a few, by the names it has in the file and in the window.
macro_rules! choice {
    ($(#[$about:meta])* $name:ident { $($(#[$one:meta])* $variant:ident = $key:literal, $shown:literal;)+ }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name { $($(#[$one])* $variant,)+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            fn key(self) -> &'static str {
                match self { $(Self::$variant => $key),+ }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $shown),+ }
            }

            fn read(table: &Table, key: &str) -> Self {
                let written = table.get(key).and_then(Value::as_str);
                Self::ALL.iter().copied().find(|known| written == Some(known.key())).unwrap_or_default()
            }
        }
    };
}

choice! {
    /// How the window is arranged.
    Layout {
        #[default]
        ThreePanes = "three-panes", "Three panes";
        ReadingBelow = "reading-below", "Reading below";
        SlimSidebar = "slim-sidebar", "Slim sidebar";
    }
}

choice! {
    /// Which new mail is told of.
    Notify {
        All = "all", "All";
        #[default]
        People = "people", "People";
        Important = "important", "Important";
        Nothing = "nothing", "None";
    }
}

choice! {
    /// When pictures from the internet are shown: getting one tells its sender it was read.
    Pictures {
        #[default]
        Ask = "ask", "Ask";
        Known = "known", "People I write to";
        Always = "always", "Always";
    }
}

choice! {
    /// What of the inbox is listed.
    Filter {
        #[default]
        Everything = "everything", "All";
        People = "people", "People";
        Newsletters = "newsletters", "Newsletters";
        Unread = "unread", "Unread";
    }
}

/// The colors accounts are told apart by, Apple's for the dark appearance.
pub const COLORS: [u32; 8] =
    [0x4c_9a_ff, 0xff_9f_0a, 0x30_d1_58, 0xff_37_5f, 0xbf_5a_f2, 0x64_d2_ff, 0xff_d6_0a, 0xac_8e_68];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub address: String,
    /// What it's called here, such as "Work". The address if nothing.
    pub name: String,
    pub color: usize,
    pub signature: String,
    pub notify: Notify,
}

impl Account {
    pub fn shown(&self) -> &str {
        if self.name.trim().is_empty() { &self.address } else { &self.name }
    }

    pub fn rgb(&self) -> u32 {
        COLORS[self.color % COLORS.len()]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub accounts: Vec<Account>,
    pub layout: Layout,
    pub filter: Filter,
    pub zoom: f32,
    /// Of messages alone, within the window's.
    pub message_zoom: f32,
    pub sidebar_width: f32,
    pub list_width: f32,
    /// The list's share of the height, over the message.
    pub list_height: f32,
    pub pictures: Pictures,
    /// Whose pictures are always shown.
    pub picture_senders: Vec<String>,
    /// Messages as plain text first.
    pub plain: bool,
    /// Light messages made dark.
    pub darken: bool,
    /// Keeps getting mail with the window closed.
    pub background: bool,
    /// How long a message sent can be called back, in seconds.
    pub undo_send: u32,
    /// Important mail first, by rules and what the user does.
    pub sorting: bool,
    /// Summaries and deadlines by a model that runs here.
    pub ai: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            layout: Layout::default(),
            filter: Filter::default(),
            zoom: 1.,
            message_zoom: 1.,
            sidebar_width: 210.,
            list_width: 340.,
            list_height: 0.42,
            pictures: Pictures::default(),
            picture_senders: Vec::new(),
            plain: false,
            darken: false,
            background: true,
            undo_send: 10,
            sorting: true,
            ai: false,
        }
    }
}

impl Settings {
    /// Reads what can be read; the rest is as it is at first.
    pub fn read(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let table: Table = text.parse().unwrap_or_default();
        let new = Self::default();
        let number = |key: &str, otherwise: f32, from: f32, to: f32| {
            let written = table.get(key).and_then(|value| value.as_float().or(value.as_integer().map(|whole| whole as f64)));
            written.map(|written| written as f32).filter(|written| written.is_finite()).unwrap_or(otherwise).clamp(from, to)
        };
        let yes = |key: &str, otherwise: bool| table.get(key).and_then(Value::as_bool).unwrap_or(otherwise);
        let mut accounts: Vec<Account> = Vec::new();
        for table in table.get("accounts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_table) {
            let text = |key: &str| table.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let account = Account {
                address: text("address"),
                name: text("name"),
                color: table.get("color").and_then(Value::as_integer).unwrap_or(0).rem_euclid(COLORS.len() as i64) as usize,
                signature: text("signature"),
                notify: Notify::read(table, "notify"),
            };
            if !account.address.is_empty() && !accounts.iter().any(|known| known.address == account.address) {
                accounts.push(account);
            }
        }
        // From before there could be several.
        if let Some(address) = table.get("account").and_then(Value::as_str)
            && accounts.is_empty()
        {
            accounts.push(Account { address: address.into(), ..Default::default() });
        }
        let senders = table.get("picture_senders").and_then(Value::as_array).into_iter().flatten();
        Self {
            accounts,
            layout: Layout::read(&table, "layout"),
            filter: Filter::read(&table, "filter"),
            zoom: number("zoom", new.zoom, 0.5, 3.),
            message_zoom: number("message_zoom", new.message_zoom, 0.5, 3.),
            sidebar_width: number("sidebar_width", new.sidebar_width, SIDEBAR.0, SIDEBAR.1),
            list_width: number("list_width", new.list_width, LIST.0, LIST.1),
            list_height: number("list_height", new.list_height, 0.15, 0.85),
            pictures: Pictures::read(&table, "pictures"),
            picture_senders: senders.filter_map(Value::as_str).map(str::to_owned).collect(),
            plain: yes("plain", new.plain),
            darken: yes("darken", new.darken),
            background: yes("background", new.background),
            undo_send: number("undo_send", new.undo_send as f32, 0., 60.) as u32,
            sorting: yes("sorting", new.sorting),
            ai: yes("ai", new.ai),
        }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let mut table = Table::new();
        let mut put = |key: &str, value: Value| table.insert(key.into(), value);
        // As it reads best, without the noise of a 32-bit number in 64 bits.
        let number = |number: f32| Value::Float((f64::from(number) * 100.).round() / 100.);
        put("layout", self.layout.key().into());
        put("filter", self.filter.key().into());
        put("zoom", number(self.zoom));
        put("message_zoom", number(self.message_zoom));
        put("sidebar_width", number(self.sidebar_width));
        put("list_width", number(self.list_width));
        put("list_height", number(self.list_height));
        put("pictures", self.pictures.key().into());
        put("picture_senders", self.picture_senders.clone().into());
        put("plain", self.plain.into());
        put("darken", self.darken.into());
        put("background", self.background.into());
        put("undo_send", i64::from(self.undo_send).into());
        put("sorting", self.sorting.into());
        put("ai", self.ai.into());
        let accounts = self.accounts.iter().map(|account| {
            let mut table = Table::new();
            table.insert("address".into(), account.address.as_str().into());
            table.insert("name".into(), account.name.as_str().into());
            table.insert("color".into(), (account.color as i64).into());
            table.insert("signature".into(), account.signature.as_str().into());
            table.insert("notify".into(), account.notify.key().into());
            Value::Table(table)
        });
        put("accounts", Value::Array(accounts.collect()));
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // In one go: never half a file.
        let new = file.with_extension("toml.new");
        std::fs::write(&new, table.to_string())?;
        std::fs::rename(new, file)
    }

    /// The first color no other account has.
    pub fn free_color(&self) -> usize {
        (0..COLORS.len()).find(|color| self.accounts.iter().all(|account| account.color != *color)).unwrap_or(self.accounts.len() % COLORS.len())
    }
}

/// What an account is called.
pub fn settings_name(settings: &Settings, address: &str) -> String {
    let known = settings.accounts.iter().find(|account| account.address == address);
    known.map_or(address, Account::shown).to_owned()
}

/// How narrow and wide the sidebar and the list can be made.
pub const SIDEBAR: (f32, f32) = (150., 420.);
pub const LIST: (f32, f32) = (220., 720.);

impl Settings {
    /// Whether a message's pictures are got from the internet without asking. `known` is whether
    /// the user wrote to its sender before.
    pub fn shows_pictures(&self, sender: &str, known: bool, spam: bool) -> bool {
        let allowed = self.picture_senders.iter().any(|allowed| allowed.eq_ignore_ascii_case(sender));
        !spam && (allowed || self.pictures == Pictures::Always || (self.pictures == Pictures::Known && known))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_shown_from_whom_the_setting_says() {
        let mut settings = Settings { picture_senders: vec!["news@example.com".into()], ..Settings::default() };
        let shows = |settings: &Settings, sender: &str, known, spam| settings.shows_pictures(sender, known, spam);
        assert!(!shows(&settings, "lina@example.com", true, false), "asks first");
        assert!(shows(&settings, "News@Example.com", false, false), "allowed for good");
        settings.pictures = Pictures::Known;
        assert!(shows(&settings, "lina@example.com", true, false));
        assert!(!shows(&settings, "stranger@example.com", false, false));
        settings.pictures = Pictures::Always;
        assert!(shows(&settings, "stranger@example.com", false, false));
        // Anyone can write any sender's name on spam.
        assert!(!shows(&settings, "lina@example.com", true, true));
        assert!(!shows(&settings, "news@example.com", false, true));
    }

    fn read(text: &str) -> Settings {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.toml");
        std::fs::write(&file, text).unwrap();
        Settings::read(&file)
    }

    #[test]
    fn nothing_or_nonsense_is_the_default() {
        assert_eq!(Settings::read(Path::new("/nowhere/settings.toml")), Settings::default());
        assert_eq!(read("this isn't toml = = "), Settings::default());
        assert_eq!(read("zoom = \"big\"\nlayout = 7\naccounts = 3"), Settings::default());
    }

    /// Settings from a later version, or edited by hand: what's known of them is kept.
    #[test]
    fn what_is_known_is_kept() {
        let settings = read("layout = \"spiral\"\nzoom = 90\nlist_width = 1\nnew = 1\nbackground = false\n[[accounts]]\naddress = \"me@gmail.com\"\ncolor = -1\n[[accounts]]\nname = \"no address\"\n");
        assert_eq!(settings.layout, Layout::ThreePanes);
        assert_eq!((settings.zoom, settings.list_width, settings.background), (3., LIST.0, false));
        assert_eq!(settings.accounts.len(), 1);
        assert_eq!(settings.accounts[0].color, COLORS.len() - 1);
    }

    /// The first version had one account, by its address alone.
    #[test]
    fn the_first_versions_account_is_still_there() {
        let settings = read("account = \"me@gmail.com\"\nlayout = \"slim-sidebar\"\n");
        assert_eq!(settings.accounts[0].address, "me@gmail.com");
        assert_eq!(settings.layout, Layout::SlimSidebar);
    }

    #[test]
    fn settings_round_trip() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("not/yet/settings.toml");
        let account = |address: &str, color| Account {
            address: address.into(),
            name: "Work \"x\"".into(),
            color,
            signature: "Me\nالسلام".into(),
            notify: Notify::Important,
        };
        for layout in Layout::ALL {
            let settings = Settings {
                accounts: vec![account("a@gmail.com", 0), account("b@gmail.com", 3)],
                layout: *layout,
                zoom: 1.25,
                message_zoom: 0.67,
                pictures: Pictures::Known,
                picture_senders: vec!["x@example.com".into()],
                undo_send: 30,
                ..Default::default()
            };
            settings.save(&file).unwrap();
            assert_eq!(Settings::read(&file), settings);
        }
        assert_eq!(Settings::read(&file).free_color(), 1);
    }
}
