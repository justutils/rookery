//! What an agent writes: one fact on each line, fields separated by tabs. The guest may be
//! hostile, so everything has a limit and becomes plain text.

use serde::{Deserialize, Serialize};

use crate::guests::Label;

const MOST_SOURCES: usize = 20;
const MOST_ITEMS: usize = 2000;
const MOST_CHARS: usize = 200;
const MOST_KEPT: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub agent: u32,
    pub system: String,
    /// The guest lets Rookery install updates.
    pub updates_allowed: bool,
    pub services: Vec<Label>,
    pub sources: Vec<Source>,
    /// The guest asks for a restart.
    pub reboot: bool,
}

/// Something in the guest that has its own updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub name: String,
    pub title: String,
    pub can_update: bool,
    pub items: Vec<Item>,
    /// How many items did not fit.
    pub more: usize,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    /// Missing for what is not installed yet.
    pub old: Option<String>,
    pub new: String,
    pub security: bool,
    /// It would remove something, so the update leaves it to the user.
    pub by_hand: bool,
}

/// Lines that it does not know are of a newer agent, and are skipped.
pub fn read_report(text: &str) -> Report {
    let mut report = Report::default();
    let mut items = 0;
    for line in text.lines() {
        let fields: Vec<String> = line.split('\t').map(plain).collect();
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let sources = &mut report.sources;
        let known = |name: &str| sources.iter().position(|one| one.name == name);
        match *fields {
            ["agent", version] => report.agent = version.parse().unwrap_or(0),
            ["system", system] => report.system = system.to_owned(),
            ["updates", allowed] => report.updates_allowed = allowed == "yes",
            ["reboot"] => report.reboot = true,
            ["service", service] => {
                let label = match service {
                    "dns" => Label::Dns,
                    "dhcp" => Label::Dhcp,
                    _ => continue,
                };
                if !report.services.contains(&label) {
                    report.services.push(label);
                }
            }
            ["source", name, title, can_update] => {
                if is_source_name(name) && known(name).is_none() && sources.len() < MOST_SOURCES {
                    sources.push(Source {
                        name: name.to_owned(),
                        title: title.to_owned(),
                        can_update: can_update == "yes",
                        items: Vec::new(),
                        more: 0,
                        error: None,
                    });
                }
            }
            ["item", name, item, old, new, flags] if !item.is_empty() => {
                let Some(index) = known(name) else { continue };
                let source = &mut sources[index];
                if items == MOST_ITEMS {
                    source.more += 1;
                    continue;
                }
                items += 1;
                source.items.push(Item {
                    name: item.to_owned(),
                    old: Some(old.to_owned()).filter(|old| !old.is_empty()),
                    new: new.to_owned(),
                    security: flags.split(',').any(|flag| flag == "security"),
                    by_hand: flags.split(',').any(|flag| flag == "hand"),
                });
            }
            ["error", name, error] => {
                if let Some(index) = known(name) {
                    sources[index].error = Some(error.to_owned());
                }
            }
            _ => {}
        }
    }
    report
}

/// How an update ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateResult {
    /// Missing if nobody knows, because the agent was interrupted.
    pub good: Option<bool>,
    pub reason: String,
    pub message: String,
    /// New configuration files that did not take the place of the present ones.
    pub kept: Vec<String>,
    pub output: String,
}

/// The facts, an empty line, and what the update wrote.
pub fn read_result(text: &str) -> UpdateResult {
    let (facts, output) = text.split_once("\n\n").unwrap_or((text, ""));
    let mut result = UpdateResult {
        output: clean_output(output),
        ..UpdateResult::default()
    };
    for line in facts.lines() {
        let Some((name, value)) = line.split_once('\t') else {
            continue;
        };
        let value = plain(value);
        match (name, value.as_str()) {
            ("outcome", "good") => result.good = Some(true),
            ("outcome", "bad") => result.good = Some(false),
            ("reason", _) => result.reason = value,
            ("message", _) => result.message = value,
            ("kept", _) if result.kept.len() < MOST_KEPT => result.kept.push(value),
            _ => {}
        }
    }
    result
}

/// What a terminal would show in the end: no colors, and no lines that were written over.
pub fn clean_output(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut start = 0;
    let mut chars = text.chars().peekable();
    while let Some(one) = chars.next() {
        match one {
            '\n' => {
                clean.push('\n');
                start = clean.len();
            }
            '\r' if chars.peek() != Some(&'\n') => clean.truncate(start),
            '\u{1b}' => {
                if chars.next_if_eq(&'[').is_some() {
                    let inside = |one: &char| !('@'..='~').contains(one);
                    while chars.next_if(inside).is_some() {}
                }
                chars.next();
            }
            '\t' => clean.push('\t'),
            one if is_hidden(one) => {}
            one => clean.push(one),
        }
    }
    clean
}

/// Names of sources go back to the guest, so they have only these characters.
pub fn is_source_name(name: &str) -> bool {
    let plain = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    (1..=32).contains(&name.len()) && name.bytes().all(plain)
}

fn is_hidden(one: char) -> bool {
    one.is_control() || matches!(one, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Without what could move the cursor or turn the text around.
fn plain(field: &str) -> String {
    let text = field.chars().take(MOST_CHARS);
    let text: String = text
        .map(|one| if is_hidden(one) { ' ' } else { one })
        .collect();
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> String {
        format!("source\t{name}\tTitle\tyes\n")
    }

    #[test]
    fn output_is_what_a_terminal_shows() {
        for (text, shown) in [
            ("a\r\nb\n", "a\nb\n"),
            ("10%\r20%\rdone\nnext", "done\nnext"),
            ("\u{1b}[1;32mgreen\u{1b}[0m\r\u{1b}[Kok", "ok"),
            ("a\tb\u{202e}c\u{7}\u{1b}", "a\tbc"),
        ] {
            assert_eq!(clean_output(text), shown);
        }
    }

    #[test]
    fn whole_report_is_read() {
        let text = "agent\t1\nsystem\tdebian 13\nupdates\tyes\nservice\tdns\nservice\tdns\n\
                    source\tapt\tPackages\tyes\n\
                    item\tapt\topenssl\t3.0\t3.1\tsecurity\n\
                    item\tapt\tlibnew\t\t1.0\t\n\
                    source\tpihole\tPi-hole\tno\nerror\tpihole\tno answer\nreboot\n";
        let item = |name: &str, old: Option<&str>, new: &str, security| Item {
            name: name.into(),
            old: old.map(str::to_owned),
            new: new.into(),
            security,
            by_hand: false,
        };
        let expected = Report {
            agent: 1,
            system: "debian 13".into(),
            updates_allowed: true,
            services: vec![Label::Dns],
            sources: vec![
                Source {
                    name: "apt".into(),
                    title: "Packages".into(),
                    can_update: true,
                    items: vec![
                        item("openssl", Some("3.0"), "3.1", true),
                        item("libnew", None, "1.0", false),
                    ],
                    more: 0,
                    error: None,
                },
                Source {
                    name: "pihole".into(),
                    title: "Pi-hole".into(),
                    can_update: false,
                    items: vec![],
                    more: 0,
                    error: Some("no answer".into()),
                },
            ],
            reboot: true,
        };
        assert_eq!(read_report(text), expected);
    }

    #[test]
    fn wrong_lines_are_skipped() {
        let text = format!(
            "{}item\tapt\tshort\t1\nitem\tapt\tlong\t1\t2\t\tx\nitem\tother\ta\t1\t2\t\n\
             source\tapt\tAgain\tno\nsource\tBad/Name\tx\tyes\nfuture\tx\nservice\tntp\n\
             item\tapt\tgood\t1\t2\t\nitem\tapt\t\t1\t2\t\n",
            source("apt")
        );
        let report = read_report(&text);
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.sources[0].title, "Title");
        let names: Vec<_> = report.sources[0]
            .items
            .iter()
            .map(|one| &one.name)
            .collect();
        assert_eq!(names, ["good"]);
        assert!(report.services.is_empty() && !report.updates_allowed);
    }

    #[test]
    fn limits_hold() {
        let long = "x".repeat(5000);
        let mut text = source("apt");
        for _ in 0..MOST_ITEMS + 7 {
            text += "item\tapt\ta\t1\t2\t\n";
        }
        for number in 0..40 {
            text += &source(&format!("s{number}"));
        }
        text += &format!("error\tapt\t{long}\u{1b}[31m\nsystem\ta\u{202e}b\rc\n");
        let report = read_report(&text);
        assert_eq!(report.sources.len(), MOST_SOURCES);
        let apt = &report.sources[0];
        assert_eq!((apt.items.len(), apt.more), (MOST_ITEMS, 7));
        assert_eq!(apt.error.as_ref().unwrap().chars().count(), MOST_CHARS);
        assert_eq!(report.system, "a b c");
    }

    #[test]
    fn names_of_sources_are_plain() {
        assert!(is_source_name("pihole") && is_source_name("my-app2"));
        for name in ["", "A", "a b", "../x", "a\n", &"x".repeat(33)] {
            assert!(!is_source_name(name), "{name:?}");
        }
    }
}
