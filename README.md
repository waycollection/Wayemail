<p align="center"><img src="assets/icon-256.png" width="128" alt="Wayemail"></p>

# Wayemail

A native Gmail client for Linux and Wayland, built with
[waykit](https://github.com/waycollection/waykit), in Rust.

- Sign in with Google in your browser: Wayemail never sees your password.
- Several accounts, with one inbox for all of them.
- New mail in a moment, with native notifications.
- Your mail kept on your computer, readable offline and searchable at once.
- Its own HTML email renderer, no web browser inside.
- What matters first, learned from what you open and answer, and one-line summaries by a small AI
  model. Both run on your computer, and only ever show things.

## Install

On Arch Linux, with [packaging/arch/PKGBUILD](packaging/arch/PKGBUILD):

```sh
cd packaging/arch && makepkg -si
```

Or build it beside [waykit](https://github.com/waycollection/waykit):

```sh
git clone https://github.com/waycollection/waykit
git clone https://github.com/waycollection/Wayemail
cd Wayemail && cargo build --release
```

It needs a Google client file of your own for now: make a **Desktop app** OAuth client in the
[Google Cloud console](https://console.cloud.google.com/apis/credentials), and save its JSON file as
`~/.config/wayemail/google-client.json`.

## Colors

Wayemail is black. To change that, make `~/.config/waykit/theme.toml`:

```toml
theme = "gtk"        # or "qt", "black", "gray", "white"
accent = "#5fe3d6"   # optional
```

Wayemail, Wayplorer, Wayview and Waydrop all use it, and open windows change with it. What else can
be in it is in [waykit's README](https://github.com/waycollection/waykit#colors).

## Keys

| Key | Does |
|---|---|
| `j` `k` | Next, previous conversation (with Shift, selects) |
| `e` `#` `!` | Archive, delete, mark as spam |
| `z` | Undo |
| `s` `l` `b` | Star, label, snooze |
| `c` `r` `a` `f` | New message, reply, reply all, forward |
| `/` | Search, as in Gmail: `from:lina has:attachment` |
| `Ctrl A` | Select all |
| `Ctrl +` `Ctrl -` `Ctrl 0` | Zoom |
| `Ctrl Alt +` `Ctrl Alt -` `Ctrl Alt 0`, or `Ctrl` and the wheel over it | Zoom of the message alone |

- [Privacy policy](PRIVACY.md)

## License

[Mozilla Public License 2.0](LICENSE). See [NOTICE](NOTICE).
