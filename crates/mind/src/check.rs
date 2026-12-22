//! What the model is given, and what of its answer is believed.

/// More than this doesn't make a line about it better, only later.
const MOST: usize = 1500;

/// A summary's longest, in characters.
const LONGEST: usize = 90;

/// A message's text without what's in the way: addresses, codes, the padding of newsletters, and
/// what's quoted.
pub fn prepare(text: &str) -> String {
    let mut clean = String::with_capacity(MOST + 64);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('>') || (line.ends_with("wrote:") && line.len() < 200) {
            continue;
        }
        for word in line.split_whitespace() {
            let unseen = |letter: char| matches!(letter, '\u{34f}' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fffc}');
            let word: String = word.chars().filter(|letter| !unseen(*letter)).collect();
            let address = word.contains("://") || word.starts_with("www.") || word.starts_with("[image:");
            // Nobody says a word that long.
            if word.is_empty() || address || word.chars().count() > 40 {
                continue;
            }
            if !clean.is_empty() && !clean.ends_with('\n') {
                clean.push(' ');
            }
            clean.push_str(&word);
        }
        if !clean.is_empty() && !clean.ends_with('\n') {
            clean.push('\n');
        }
        if clean.len() > MOST {
            let mut end = MOST;
            while !clean.is_char_boundary(end) {
                end -= 1;
            }
            clean.truncate(end);
            break;
        }
    }
    clean.trim_end().to_owned()
}

fn numbers(text: &str) -> Vec<String> {
    text.split(|letter: char| !letter.is_ascii_digit()).filter(|number| !number.is_empty()).map(str::to_owned).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// The model's answer as a line to show, or nothing if it isn't one that can be believed.
pub fn clean(answer: &str, from: &str, subject: &str, text: &str) -> Option<String> {
    let mut line = answer.lines().map(str::trim).find(|line| !line.is_empty())?;
    for start in ["Summary:", "**Summary:**", "Answer:", "Line:", "- ", "* "] {
        line = line.strip_prefix(start).map_or(line, str::trim);
    }
    let mut line = line.trim_matches(|letter: char| matches!(letter, '"' | '“' | '”' | '*' | '`' | '\'')).trim().to_owned();
    // It's plain that it's about an email.
    for start in ["This email is about ", "The email is about ", "This email ", "The email ", "This message ", "The message ", "Email about "] {
        if let Some(rest) = line.strip_prefix(start) {
            let mut letters = rest.chars();
            line = letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default();
            break;
        }
    }
    let line = line.trim_end_matches('.').trim();
    let source = format!("{from} {subject} {text}");
    let known = numbers(&source);
    // A number that isn't in the message is made up, and the line with it.
    if numbers(line).iter().any(|number| !known.contains(number)) {
        return None;
    }
    let (said, given) = (words(line), words(&source));
    if said.len() < 3 {
        return None;
    }
    // Most of what it says should be in the message, by its words' beginnings.
    let begins = |word: &str| word.chars().take(4).collect::<String>();
    let given: std::collections::HashSet<String> = given.iter().map(|word| begins(word)).collect();
    let long: Vec<&String> = said.iter().filter(|word| word.chars().count() > 3).collect();
    let backed = long.iter().filter(|word| given.contains(&begins(word))).count();
    if long.len() > 1 && backed * 2 < long.len() {
        return None;
    }
    // Only the subject again says nothing.
    if said == words(subject) {
        return None;
    }
    // Going around in circles.
    if said.len() >= 8 && said.windows(3).enumerate().any(|(at, three)| said[at + 3..].windows(3).any(|other| other == three)) {
        return None;
    }
    if line.chars().count() <= LONGEST {
        return Some(line.to_owned());
    }
    // Cut at a word, rather than in one.
    let short: String = line.chars().take(LONGEST).collect();
    let end = short.rfind(' ').unwrap_or(short.len());
    Some(format!("{}…", short[..end].trim_end_matches([',', ';', ':', '-', ' '])))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Your order of 2 lamps leaves the warehouse on December 24. Track the parcel on our site.";

    fn check(answer: &str) -> Option<String> {
        clean(answer, "Pine & Oak", "Order update", TEXT)
    }

    #[test]
    fn answers_are_tidied() {
        assert_eq!(check("Summary: \"Your 2 lamps leave the warehouse on December 24.\"\nMore").as_deref(), Some("Your 2 lamps leave the warehouse on December 24"));
        assert_eq!(check("This email says your order leaves the warehouse").as_deref(), Some("Says your order leaves the warehouse"));
    }

    #[test]
    fn what_isnt_in_the_message_isnt_believed() {
        assert_eq!(check("Your 2 lamps arrive on December 26"), None, "a made up date");
        assert_eq!(check("Meeting with finance about quarterly budget"), None, "about something else");
        assert_eq!(check("Order update"), None, "too little");
        assert_eq!(check(""), None);
        let circles = "your order leaves your order leaves your order leaves your order leaves";
        assert_eq!(check(circles), None);
    }

    #[test]
    fn long_answers_end_at_a_word() {
        let long = check("Your order of lamps leaves the warehouse and the parcel can be tracked on our site and the order leaves the site").unwrap_or_default();
        assert!(long.ends_with('…') && long.chars().count() <= LONGEST + 1, "{long}");
    }

    #[test]
    fn the_model_gets_words_only() {
        let text = "Hi\u{200b} there\n\n  see https://x.example/a?b=c now\n> old\nOn Monday, Lina wrote:\n[image: Logo] end";
        assert_eq!(prepare(text), "Hi there\nsee now\nLogo] end");
        assert!(prepare(&"قهوة ".repeat(2000)).len() <= MOST);
    }
}
