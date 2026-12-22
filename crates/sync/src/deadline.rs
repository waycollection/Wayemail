//! By when something is wanted, read from what a message says: no model is asked, as a date that's
//! made up is worse than none.

/// Days since 1970 of a date.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    365 * year + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + of_year - 719_468
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: [&str; 7] = ["thursday", "friday", "saturday", "sunday", "monday", "tuesday", "wednesday"];

/// What comes before a date that's a deadline.
const BEFORE: [&str; 17] = [
    "by", "before", "until", "due", "due on", "due by", "deadline is", "deadline:", "deadline", "no later than", "ends", "ends on",
    "expires", "expires on", "closes", "closes on", "rsvp by",
];

fn month(word: &str) -> Option<i64> {
    let begins = word.get(..3)?;
    let at = MONTHS.iter().position(|month| *month == begins)?;
    let whole = [
        "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december",
    ][at];
    // `march` and `mar`, and not `marketing`.
    (whole.starts_with(word) || word == "sept").then_some(at as i64 + 1)
}

/// The date these words begin with, as days since 1970, when the message is from `today`.
fn date(words: &[&str], today: i64, year: i64) -> Option<i64> {
    let bare = |at: usize| words.get(at).map(|word| word.trim_matches(|letter: char| !letter.is_alphanumeric()));
    let number = |text: &str| -> Option<i64> {
        let digits = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
        let end = &text[digits.len()..];
        (matches!(end, "" | "st" | "nd" | "rd" | "th") && digits.len() <= 2).then(|| digits.parse().ok()).flatten().filter(|day| (1..=31).contains(day))
    };
    let first = bare(0)?;
    match first {
        "today" | "tonight" => return Some(today),
        "tomorrow" => return Some(today + 1),
        "the" | "this" | "on" | "next" => return date(&words[1..], today, year),
        _ => {}
    }
    if let Some(at) = WEEKDAYS.iter().position(|day| *day == first) {
        // A day's name and then its date: the date says more.
        if let Some(date) = words.get(1..).and_then(|rest| date(rest, today, year)).filter(|_| bare(1).is_some_and(|word| month(word).is_some())) {
            return Some(date);
        }
        // 1970 began on a Thursday.
        let ahead = (at as i64 - today).rem_euclid(7);
        return Some(today + if ahead == 0 { 7 } else { ahead });
    }
    // `2026-12-30`
    let parts: Vec<i64> = first.split('-').filter_map(|part| part.parse().ok()).collect();
    if let [year, month, day] = parts[..]
        && (2000..2100).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        return Some(days(year, month, day));
    }
    let (month, day, next) = match (month(first), number(first)) {
        (Some(month), _) => (month, number(bare(1)?)?, 2),
        (_, Some(day)) => {
            let of = usize::from(bare(1) == Some("of"));
            (self::month(bare(1 + of)?)?, day, 2 + of)
        }
        _ => return None,
    };
    let written = bare(next).and_then(|word| word.parse::<i64>().ok()).filter(|year| (2000..2100).contains(year));
    let date = days(written.unwrap_or(year), month, day);
    // `January 5` in December is next year's.
    Some(if written.is_none() && date < today - 31 { days(year + 1, month, day) } else { date })
}

/// The deadline in a message from `sent`, if it says one: the end of that day, in seconds since
/// 1970. `offset` is how far the user's clock is ahead of the one days are counted by here.
pub fn deadline(text: &str, sent: i64, offset: i64) -> Option<i64> {
    let today = (sent + offset).div_euclid(86_400);
    // The year today is in: near enough by its length, then exactly.
    let mut year = 1970 + today * 400 / 146_097;
    while days(year + 1, 1, 1) <= today {
        year += 1;
    }
    while days(year, 1, 1) > today {
        year -= 1;
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut found: Option<i64> = None;
    for at in 0..words.len() {
        let after = BEFORE.iter().filter_map(|before| {
            let count = before.split(' ').count();
            let here = words.get(at..at + count)?;
            let same = before.split(' ').zip(here).all(|(wanted, word)| wanted == word.trim_matches(|letter: char| matches!(letter, '(' | '"' | '“')));
            same.then_some(at + count)
        });
        for next in after {
            if let Some(date) = words.get(next..).and_then(|rest| date(&rest[..rest.len().min(6)], today, year))
                // One that's long past or years off is about something else.
                && (today..today + 400).contains(&date)
            {
                found = Some(found.map_or(date, |known| known.min(date)));
            }
        }
    }
    found.map(|day| day * 86_400 - offset + 86_399)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tuesday, December 22, 2026, at 11 in the morning, three hours ahead.
    const SENT: i64 = 1_797_926_400;

    fn day(text: &str) -> Option<i64> {
        deadline(text, SENT, 3 * 3600).map(|end| (end + 3 * 3600) / 86_400 - (SENT + 3 * 3600) / 86_400)
    }

    #[test]
    fn deadlines_are_found() {
        assert_eq!(day("Please reply by Friday."), Some(3));
        assert_eq!(day("Reply by Tuesday"), Some(7));
        assert_eq!(day("The form is due tomorrow, thanks"), Some(1));
        assert_eq!(day("Apply before January 15, 2027!"), Some(24));
        assert_eq!(day("RSVP by 5 January"), Some(14));
        assert_eq!(day("Deadline: 2026-12-30"), Some(8));
        assert_eq!(day("It ends on the 31st of December"), Some(9));
        assert_eq!(day("due by Monday, December 28"), Some(6));
        // The first of several.
        assert_eq!(day("Register by January 10 and pay by December 24."), Some(2));
    }

    #[test]
    fn what_isnt_one_isnt_taken_for_one() {
        for text in [
            "We met on Friday", "by the way, see you", "written by May Chen", "by marketing 5", "due 45 January", "before 2020-01-01",
            "since January 3", "by January", "", "by", "expires in 3 days",
        ] {
            assert_eq!(day(text), None, "{text}");
        }
    }
}
