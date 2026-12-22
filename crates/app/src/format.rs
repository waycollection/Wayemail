//! Dates and sizes as they're shown.

use jiff::{Timestamp, Zoned};

fn local(at: i64, now: &Zoned) -> Option<Zoned> {
    // The very last times have no local one everywhere.
    let stamp = Timestamp::from_second(at).ok()?;
    (stamp < Timestamp::MAX).then(|| stamp.to_zoned(now.time_zone().clone()))
}

/// The day, when it isn't today.
fn day(at: &Zoned, now: &Zoned) -> Option<String> {
    let (day, today) = (at.date(), now.date());
    if day == today {
        None
    } else if today.yesterday().is_ok_and(|yesterday| day == yesterday) {
        Some("Yesterday".into())
    } else if day.year() == today.year() {
        Some(at.strftime("%b %-d").to_string())
    } else {
        Some(at.strftime("%b %-d, %Y").to_string())
    }
}

/// The time for today's, the day for the rest.
pub fn date(at: i64, now: &Zoned) -> String {
    let Some(at) = local(at, now) else {
        return String::new();
    };
    day(&at, now).unwrap_or_else(|| at.strftime("%H:%M").to_string())
}

/// With the time, for an open message.
pub fn full_date(at: i64, now: &Zoned) -> String {
    let Some(at) = local(at, now) else {
        return String::new();
    };
    format!("{}, {}", day(&at, now).as_deref().unwrap_or("Today"), at.strftime("%H:%M"))
}

pub fn size(bytes: u32) -> String {
    let kilobytes = f64::from(bytes) / 1024.;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if kilobytes < 999.5 {
        format!("{kilobytes:.0} KB")
    } else {
        format!("{:.1} MB", kilobytes / 1024.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Zoned {
        format!("{text}[Asia/Riyadh]").parse().unwrap()
    }

    fn shown(text: &str) -> String {
        date(at(text).timestamp().as_second(), &at("2026-12-22T11:00:00"))
    }

    #[test]
    fn dates_read_as_in_the_mockup() {
        assert_eq!(shown("2026-12-22T10:42:00"), "10:42");
        assert_eq!(shown("2026-12-22T00:00:00"), "00:00");
        assert_eq!(shown("2026-12-21T23:59:00"), "Yesterday");
        assert_eq!(shown("2026-12-20T10:42:00"), "Dec 20");
        assert_eq!(shown("2025-12-20T10:42:00"), "Dec 20, 2025");
        // A clock that's behind: still a date, not "tomorrow".
        assert_eq!(shown("2026-12-23T10:42:00"), "Dec 23");
        assert_eq!(date(i64::MAX, &at("2026-12-22T11:00:00")), "");
    }

    #[test]
    fn full_dates() {
        let full = |text| full_date(at(text).timestamp().as_second(), &at("2026-12-22T11:00:00"));
        assert_eq!(full("2026-12-22T10:42:00"), "Today, 10:42");
        assert_eq!(full("2026-12-21T09:05:00"), "Yesterday, 09:05");
        assert_eq!(full("2025-12-20T10:42:00"), "Dec 20, 2025, 10:42");
    }

    #[test]
    fn sizes() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(84 * 1024), "84 KB");
        assert_eq!(size(1_258_291), "1.2 MB");
    }
}
