//! Pictures in messages: those that came with them, and once allowed, those from the internet.
//! Those are asked for without saying who asks: no cookies, no referrer, nothing about the user.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io::{Cursor, Read as _},
    net::{IpAddr, ToSocketAddrs as _},
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::Duration,
};
use waykit::{Image, ImageFormat};

/// More than this isn't a picture for a message.
const BIGGEST: u64 = 12 * 1024 * 1024;

/// A side longer than this only takes memory, and so do more pixels than this, over all of a moving
/// picture's frames.
const LONGEST: u32 = 12_000;
const PIXELS: u64 = 60_000_000;

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone)]
pub enum State {
    Loading,
    Here(Picture),
    Failed,
}

/// The pictures known by now, by their addresses.
#[derive(Default)]
pub struct Pictures {
    known: HashMap<String, State>,
    /// Counts what came, so that pages know to be laid out again.
    pub version: usize,
}

impl Pictures {
    pub fn get(&self, address: &str) -> Option<&Picture> {
        match self.known.get(address)? {
            State::Here(picture) => Some(picture),
            _ => None,
        }
    }

    pub fn is_known(&self, address: &str) -> bool {
        self.known.contains_key(address)
    }

    pub fn put(&mut self, address: String, state: State) {
        if !matches!(state, State::Loading) {
            self.version += 1;
        }
        self.known.insert(address, state);
    }
}

/// Reads a picture, if it's of a kind that's shown.
pub fn read(bytes: Vec<u8>) -> Option<Picture> {
    let format = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => ImageFormat::Png,
        image::ImageFormat::Jpeg => ImageFormat::Jpeg,
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        image::ImageFormat::Bmp => ImageFormat::Bmp,
        _ => return None,
    };
    let (width, height) = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    // Each frame of a GIF comes with this before it. A WebP's are named.
    let frames = match format {
        ImageFormat::Gif => bytes.windows(3).filter(|three| *three == [0x21, 0xf9, 0x04]).count(),
        ImageFormat::Webp => bytes.windows(4).filter(|four| *four == b"ANMF").count(),
        _ => 1,
    };
    let pixels = u64::from(width) * u64::from(height) * (frames as u64).max(1);
    let fits = width > 0 && height > 0 && width <= LONGEST && height <= LONGEST && pixels <= PIXELS;
    fits.then(|| Picture { image: Arc::new(Image::from_bytes(format, bytes)), width: width as f32, height: height as f32 })
}

/// Whether an address is on the internet: a message must not reach into the network it's read in.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4() {
                return is_public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80)
        }
    }
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        // Followed by hand, to look at each address on the way.
        .max_redirects(0)
        .max_redirects_will_error(false)
        // As little to be told apart by as there can be.
        .user_agent("Mozilla/5.0")
        .build()
        .into()
});

/// Gets a picture from the internet. Not on the window's thread.
pub fn fetch(address: &str) -> Option<Picture> {
    let kept = folder().join(format!("{:016x}", {
        let mut hasher = DefaultHasher::new();
        address.hash(&mut hasher);
        hasher.finish()
    }));
    if let Some(picture) = std::fs::read(&kept).ok().and_then(read) {
        return Some(picture);
    }
    let mut url = url::Url::parse(address).ok()?;
    for _ in 0..6 {
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = url.host_str()?.trim_matches(['[', ']']).to_owned();
        let port = url.port_or_known_default()?;
        if !(host.as_str(), port).to_socket_addrs().ok()?.all(|found| is_public(found.ip())) {
            return None;
        }
        let mut reply = AGENT.get(url.as_str()).header("Accept", "image/*").call().ok()?;
        if reply.status().is_redirection() {
            url = url.join(reply.headers().get("location")?.to_str().ok()?).ok()?;
            continue;
        }
        let mut bytes = Vec::new();
        reply.body_mut().as_reader().take(BIGGEST + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > BIGGEST {
            return None;
        }
        let picture = read(bytes)?;
        std::fs::create_dir_all(folder()).ok();
        std::fs::write(&kept, &picture.image.bytes).ok();
        return Some(picture);
    }
    None
}

fn folder() -> PathBuf {
    crate::places::cache("pictures")
}

/// Keeps the folder of pictures small: the oldest go first. Not on the window's thread.
pub fn tidy() {
    const MOST: u64 = 200 * 1024 * 1024;
    let Ok(files) = std::fs::read_dir(folder()) else {
        return;
    };
    let mut files: Vec<_> = files
        .filter_map(|file| {
            let file = file.ok()?;
            let about = file.metadata().ok()?;
            Some((about.modified().ok()?, about.len(), file.path()))
        })
        .collect();
    files.sort();
    let mut whole: u64 = files.iter().map(|(_, size, _)| size).sum();
    for (_, size, file) in files {
        if whole <= MOST {
            break;
        }
        if std::fs::remove_file(file).is_ok() {
            whole -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_internet_is_asked() {
        for inside in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.1"] {
            assert!(!is_public(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["8.8.8.8", "2606:4700::1111"] {
            assert!(is_public(outside.parse().unwrap()), "{outside}");
        }
        assert!(fetch("file:///etc/passwd").is_none());
        assert!(fetch("http://localhost:1/x.png").is_none());
        assert!(fetch("not an address").is_none());
    }

    #[test]
    fn pictures_are_read_by_what_they_are() {
        let mut png = Vec::new();
        image::RgbImage::new(3, 2).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let picture = read(png).unwrap();
        assert_eq!((picture.width, picture.height), (3., 2.));
        assert!(read(b"<svg onload=x>".to_vec()).is_none());
        assert!(read(vec![]).is_none());
    }

    /// A few bytes that would take gigabytes to show.
    #[test]
    fn pictures_that_fill_the_memory_arent_read() {
        let gif = |side: u16, frames: usize| {
            let side = side.to_le_bytes();
            let head = [b"GIF89a", &side[..], &side[..], &[0, 0, 0]].concat();
            let frame = [&[0x21, 0xf9, 0x04, 0, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0], &side[..], &side[..], &[0, 2, 2, 0x4c, 0x01, 0, 0x3b]].concat();
            head.into_iter().chain(frame.repeat(frames)).collect::<Vec<u8>>()
        };
        assert!(read(gif(300, 20)).is_some());
        assert!(read(gif(11_000, 1)).is_none());
        assert!(read(gif(2000, 400)).is_none());
    }
}
