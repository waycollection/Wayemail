//! Stylesheets, read tolerantly: what isn't understood is skipped, as browsers do.

/// The declarations of a style, such as `color: red; width: 10px !important`.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Any of these, each all of its conditions. None: always.
    pub media: Option<Vec<Vec<Condition>>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    MinWidth(f32),
    MaxWidth(f32),
    Dark(bool),
    Never,
}

/// What a selector's part must be, from the last to the first, each with how it stands to the one
/// after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    pub parts: Vec<(Relation, Compound)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// The element itself.
    Same,
    Ancestor,
    Parent,
    /// The one right before.
    Previous,
    /// Any before.
    Earlier,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// `[name]`, or with a value: how it's compared, and to what.
    pub attributes: Vec<(String, Option<(char, String)>)>,
    pub first_child: bool,
    pub last_child: bool,
}

impl Selector {
    /// How particular it is: ids, then classes, then tags.
    pub fn weight(&self) -> (usize, usize, usize) {
        self.parts.iter().fold((0, 0, 0), |(ids, classes, tags), (_, part)| {
            (
                ids + usize::from(part.id.is_some()),
                classes
                    + part.classes.len()
                    + part.attributes.len()
                    + usize::from(part.first_child)
                    + usize::from(part.last_child),
                tags + usize::from(part.tag.is_some()),
            )
        })
    }
}

fn without_comments(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("/*") {
        clean.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, after)| after);
    }
    // Styles in old mail hide in HTML's comments.
    (clean + rest).replace("<!--", "").replace("-->", "")
}

/// Splits at a character, but not within quotes or brackets.
pub fn split(text: &str, at: impl Fn(char) -> bool) -> Vec<&str> {
    let (mut parts, mut from, mut depth, mut quote) = (Vec::new(), 0, 0_i32, None);
    for (index, letter) in text.char_indices() {
        match (quote, letter) {
            (Some(open), _) => {
                if letter == open {
                    quote = None;
                }
            }
            (None, '"' | '\'') => quote = Some(letter),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = (depth - 1).max(0),
            _ if depth == 0 && at(letter) => {
                parts.push(&text[from..index]);
                from = index + letter.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[from..]);
    parts
}

pub fn declarations(text: &str) -> Vec<Declaration> {
    let text = without_comments(text);
    split(&text, |letter| letter == ';')
        .into_iter()
        .filter_map(|part| {
            let (name, value) = part.split_once(':')?;
            let (name, mut value) = (name.trim().to_ascii_lowercase(), value.trim());
            let important = value.rsplit_once('!').filter(|(_, word)| word.trim().eq_ignore_ascii_case("important"));
            if let Some((before, _)) = important {
                value = before.trim();
            }
            let known = !name.is_empty() && !value.is_empty();
            known.then(|| Declaration { name, value: value.into(), important: important.is_some() })
        })
        .collect()
}

/// Of one stylesheet, in bytes, and of rules in it: many times what real mail has.
const MOST: usize = 1 << 20;
const MOST_RULES: usize = 20_000;

/// How many conditions `@media` may give to choose from, and how long a selector may be.
const MOST_CHOICES: usize = 64;
const LONGEST: usize = 1000;

pub fn rules(text: &str) -> Vec<Rule> {
    let text = without_comments(&text[..text.floor_char_boundary(MOST)]);
    let mut rules = Vec::new();
    read_rules(&text, None, &mut rules, 0);
    rules
}

/// Where the block that opens at the start of `text` (after its `{`) closes.
fn block_end(text: &str) -> usize {
    let (mut depth, mut quote) = (1, None);
    for (index, letter) in text.char_indices() {
        match (quote, letter) {
            (Some(open), _) if letter == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(letter),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return index;
                }
            }
            _ => {}
        }
    }
    text.len()
}

fn read_rules(text: &str, media: Option<&Vec<Vec<Condition>>>, rules: &mut Vec<Rule>, depth: usize) {
    let mut rest = text;
    while let Some(open) = rest.find('{').filter(|_| rules.len() < MOST_RULES) {
        // `@import ...;` has no block.
        let head = rest[..open].rsplit(';').next().unwrap_or_default().trim();
        let inner = &rest[open + 1..];
        let end = block_end(inner);
        let block = &inner[..end];
        rest = inner.get(end + 1..).unwrap_or_default();
        if let Some(query) = head.strip_prefix("@media") {
            let query = conditions(query);
            // One within another must both hold: joined, that's every pair.
            let joined = match media {
                None => query,
                Some(outer) => outer
                    .iter()
                    .flat_map(|one| query.iter().map(move |other| [one.as_slice(), other.as_slice()].concat()))
                    .take(MOST_CHOICES)
                    .collect(),
            };
            if depth < 4 {
                read_rules(block, Some(&joined), rules, depth + 1);
            }
        } else if !head.starts_with('@') {
            // Each on its own: one that isn't understood doesn't take the others with it. Mail
            // relies on that more than on the standard.
            let selectors: Vec<Selector> =
                split(head, |letter| letter == ',').into_iter().filter_map(selector).collect();
            if !selectors.is_empty() {
                rules.push(Rule { selectors, declarations: declarations(block), media: media.cloned() });
            }
        }
    }
}

fn conditions(query: &str) -> Vec<Vec<Condition>> {
    // `screen and(max-width:600px)` is written as well.
    split(&query.to_ascii_lowercase().replace('(', " (").replace(')', ") "), |letter| letter == ',').into_iter().take(MOST_CHOICES).map(all_of).collect()
}

fn all_of(query: &str) -> Vec<Condition> {
    let mut all = Vec::new();
    for word in split(query, char::is_whitespace) {
        let Some(inner) = word.strip_prefix('(') else {
            match word {
                "" | "and" | "only" | "screen" | "all" => {}
                // `print`, `not`, and what isn't known.
                _ => all.push(Condition::Never),
            }
            continue;
        };
        let inner = inner.trim_end_matches(')');
        let (name, value) = inner.split_once(':').unwrap_or((inner, ""));
        let value = value.trim();
        let pixels = || {
            let digits = value.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
            let number: f32 = digits.trim().parse().ok()?;
            Some(if value.ends_with("em") { number * 16. } else { number })
        };
        all.push(match name.trim() {
            "max-width" | "max-device-width" => pixels().map_or(Condition::Never, Condition::MaxWidth),
            "min-width" | "min-device-width" => pixels().map_or(Condition::Never, Condition::MinWidth),
            "prefers-color-scheme" => Condition::Dark(value == "dark"),
            _ => Condition::Never,
        });
    }
    all
}

/// Reads a selector. Nothing if it has something that isn't known, such as `:hover`.
fn selector(text: &str) -> Option<Selector> {
    let text = text.trim();
    if text.is_empty() || text.len() > LONGEST {
        return None;
    }
    let mut parts: Vec<(Relation, Compound)> = Vec::new();
    // How the next part found stands to the one after it, which is what's kept with it.
    let mut links = Vec::new();
    let mut link = None;
    for word in split(text, char::is_whitespace) {
        let mut rest = word;
        while !rest.is_empty() {
            let end = split(rest, |letter| matches!(letter, '>' | '+' | '~'))[0].len();
            let (compound, after) = rest.split_at(end);
            if !compound.is_empty() {
                if !parts.is_empty() {
                    links.push(link.take().unwrap_or(Relation::Ancestor));
                }
                parts.push((Relation::Same, read_compound(compound)?));
            }
            let mut letters = after.chars();
            link = match letters.next() {
                Some('>') => Some(Relation::Parent),
                Some('+') => Some(Relation::Previous),
                Some('~') => Some(Relation::Earlier),
                _ => link,
            };
            rest = letters.as_str();
        }
    }
    for (part, link) in parts.iter_mut().zip(links) {
        part.0 = link;
    }
    parts.reverse();
    (!parts.is_empty()).then_some(Selector { parts })
}

fn read_compound(text: &str) -> Option<Compound> {
    let mut compound = Compound::default();
    let mut rest = text;
    let word = |rest: &str| {
        rest.find(|letter: char| matches!(letter, '.' | '#' | '[' | ':')).unwrap_or(rest.len())
    };
    let end = word(rest);
    if end > 0 {
        let tag = &rest[..end];
        if tag != "*" {
            compound.tag = Some(tag.to_ascii_lowercase());
        }
        rest = &rest[end..];
    }
    while let Some(kind) = rest.chars().next() {
        rest = &rest[kind.len_utf8()..];
        if kind == '[' {
            let end = rest.find(']')?;
            let inner = &rest[..end];
            rest = &rest[end + 1..];
            compound.attributes.push(match inner.split_once('=') {
                None => (inner.trim().to_ascii_lowercase(), None),
                Some((name, value)) => {
                    let how = name.chars().last().filter(|letter| "~^$*|".contains(*letter));
                    let name = name.trim_end_matches(|letter| "~^$*|".contains(letter)).trim();
                    let value = value.trim().trim_matches(['"', '\'']);
                    (name.to_ascii_lowercase(), Some((how.unwrap_or('='), value.into())))
                }
            });
            continue;
        }
        let end = word(rest);
        let name = &rest[..end];
        rest = &rest[end..];
        if name.is_empty() {
            return None;
        }
        match kind {
            '.' => compound.classes.push(name.into()),
            '#' => compound.id = Some(name.into()),
            ':' => match name.to_ascii_lowercase().as_str() {
                "first-child" => compound.first_child = true,
                "last-child" => compound.last_child = true,
                "link" if compound.tag.as_deref() == Some("a") => {}
                _ => return None,
            },
            _ => return None,
        }
    }
    Some(compound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(name: &str, value: &str, important: bool) -> Declaration {
        Declaration { name: name.into(), value: value.into(), important }
    }

    #[test]
    fn declarations_are_read_tolerantly() {
        assert_eq!(
            declarations("COLOR: Red;; width:10px!important ; /* x: y; */ background:url('a;b:c') ; nonsense; a:; font-family:\"A;B\", c"),
            [
                declared("color", "Red", false),
                declared("width", "10px", true),
                declared("background", "url('a;b:c')", false),
                declared("font-family", "\"A;B\", c", false),
            ]
        );
    }

    #[test]
    fn rules_and_media() {
        let read = rules(
            "<!-- @import url(x.css); p, .a.b:hover, td.c > a { color: red } \
             @media only screen and (max-width: 600px) { .m { width: 100% !important } } \
             @media (prefers-color-scheme: dark), print { #d { color: white } } \
             @font-face { font-family: x } } .after { margin: 0 } -->",
        );
        assert_eq!(read[0].selectors.len(), 2);
        assert_eq!(read[1].media, Some(vec![vec![Condition::MaxWidth(600.)]]));
        assert_eq!(
            rules("@media screen and(min-width:1px)and (max-width : 9px){a{b:c}}")[0].media,
            Some(vec![vec![Condition::MinWidth(1.), Condition::MaxWidth(9.)]])
        );
        assert_eq!(read[2].media, Some(vec![vec![Condition::Dark(true)], vec![Condition::Never]]));
        // A brace too many costs one rule at most.
        assert!(read.len() >= 3);
    }

    #[test]
    fn selectors_go_from_last_to_first() {
        let read = selector("table.x>td a[href^='http']").unwrap();
        let relations: Vec<Relation> = read.parts.iter().map(|(relation, _)| *relation).collect();
        assert_eq!(relations, [Relation::Same, Relation::Ancestor, Relation::Parent]);
        assert_eq!(read.parts[0].1.attributes, [("href".into(), Some(('^', "http".into())))]);
        assert_eq!(read.parts[2].1.classes, ["x"]);
        assert_eq!(read.weight(), (0, 2, 3));
        assert_eq!(selector("a:hover"), None);
        assert_eq!(selector("u + .body").unwrap().parts[1].0, Relation::Previous);
    }

    #[test]
    fn nothing_makes_it_panic() {
        for text in ["{", "}", "a{", "@media{", "@media (", "a[", "a[b", ".", "#", "::", "a{b:'", "/*", "é{ü:ß}", "@media x{@media y{@media z{@media w{@media v{a{b:c}}}}}}"] {
            rules(text);
            declarations(text);
        }
    }
}
