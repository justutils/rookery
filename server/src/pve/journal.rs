//! Reads the log of a node, which can be much longer than anyone wants to see.

use futures_util::{Stream, StreamExt, pin_mut, stream};
use reqwest::{Response, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::types::JournalRecord;
use super::{Level, LogEntry, PveError};

const MOST_BYTES: usize = 8 << 20;
const MOST_ENTRIES: usize = 5000;
/// With the places in the log at both ends, and one more to know that there was more.
const MOST_ELEMENTS: usize = MOST_ENTRIES + 3;

/// What to read. Levels and services need a node that has them.
#[derive(Clone, Debug, Default)]
pub struct LogQuery {
    pub level: Option<Level>,
    pub service: Option<String>,
    /// From and to, both in seconds. Without it, the last messages.
    pub range: Option<(i64, i64)>,
    /// The place in the log where an answer began. The messages before it are read.
    pub before: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LogPage {
    /// Whether the node knows the level of each message.
    pub levels: bool,
    /// From the oldest.
    pub entries: Vec<LogEntry>,
    pub before: Option<String>,
    /// There was more, after the last of these.
    pub cut: bool,
}

/// The part of the address after the question mark.
pub(super) fn address(query: &LogQuery, levels: bool, lines: u32) -> Result<String, PveError> {
    let mut parts: Vec<(&str, String)> = Vec::new();
    match query.range {
        Some((from, to)) => {
            parts.push(("since", from.to_string()));
            parts.push(("until", to.to_string()));
        }
        None => {
            parts.push(("lastentries", lines.to_string()));
            parts.extend(query.before.clone().map(|cursor| ("endcursor", cursor)));
        }
    }
    if levels {
        parts.push(("structured", "1".into()));
        let level = query.level.map(|level| level.priority().to_string());
        parts.extend(level.map(|level| ("priority", level)));
        parts.extend(query.service.clone().map(|service| ("service", service)));
    }
    let url = Url::parse_with_params("https://node/", parts);
    let url = url.map_err(|error| PveError::Invalid(error.to_string()))?;
    Ok(url.query().unwrap_or_default().to_owned())
}

pub(super) async fn read(response: Response, levels: bool) -> Result<LogPage, PveError> {
    let chunks = stream::unfold(response, |mut response| async {
        let chunk = response.chunk().await.transpose()?;
        let chunk = chunk.map_err(|error| PveError::Unreachable(super::client::describe(&error)));
        Some((chunk, response))
    });
    let (text, cut) = collect(chunks).await?;
    page(&text, cut, levels)
}

/// Stops reading at the limit. Whoever sends the rest finds the connection closed.
async fn collect<B: AsRef<[u8]>>(
    chunks: impl Stream<Item = Result<B, PveError>>,
) -> Result<(Vec<u8>, bool), PveError> {
    pin_mut!(chunks);
    let mut text = Vec::new();
    while let Some(chunk) = chunks.next().await {
        text.extend_from_slice(chunk?.as_ref());
        if text.len() > MOST_BYTES {
            return Ok((text, true));
        }
    }
    Ok((text, false))
}

fn page(text: &[u8], cut: bool, levels: bool) -> Result<LogPage, PveError> {
    let (mut before, mut entries) = (None, Vec::new());
    let (complete, full);
    if levels {
        let records;
        (records, complete) = elements::<JournalRecord>(text)?;
        full = records.len() == MOST_ELEMENTS;
        before = records.iter().find_map(JournalRecord::cursor);
        entries.extend(records.into_iter().filter_map(JournalRecord::into_entry));
    } else {
        let mut lines;
        (lines, complete) = elements::<String>(text)?;
        full = lines.len() == MOST_ELEMENTS;
        // The first and the last are places in the log, not messages.
        if complete && lines.len() > 1 {
            lines.pop();
        }
        let mut lines = lines.into_iter();
        before = lines.next().or(before);
        entries.extend(lines.map(|message| LogEntry {
            time: None,
            source: String::new(),
            message,
            level: None,
        }));
    }
    if !complete && !cut && !full {
        return Err(PveError::Invalid("the log ends too early".into()));
    }
    let cut = cut || entries.len() > MOST_ENTRIES;
    entries.truncate(MOST_ENTRIES);
    let before = before.filter(|_| !entries.is_empty());
    Ok(LogPage {
        levels,
        entries,
        before,
        cut,
    })
}

/// The first elements of `{"data":[...]}`, and whether the end is there. The text can stop anywhere.
fn elements<T: DeserializeOwned>(text: &[u8]) -> Result<(Vec<T>, bool), PveError> {
    let wrong = |text: String| PveError::Invalid(format!("the log cannot be read: {text}"));
    let key = b"\"data\"";
    let start = text.windows(key.len()).position(|part| part == key);
    let mut rest = start.map_or(&[][..], |start| &text[start + key.len()..]);
    let open = rest.iter().position(|byte| *byte == b'[');
    rest = &rest[open.ok_or_else(|| wrong("no list".into()))? + 1..];
    let mut found = Vec::new();
    loop {
        let skip = |byte: &u8| !byte.is_ascii_whitespace() && *byte != b',';
        let Some(next) = rest.iter().position(skip) else {
            return Ok((found, false));
        };
        rest = &rest[next..];
        if rest[0] == b']' {
            return Ok((found, true));
        }
        let mut values = serde_json::Deserializer::from_slice(rest).into_iter::<T>();
        match values.next() {
            Some(Ok(value)) => found.push(value),
            Some(Err(error)) if !error.is_eof() => return Err(wrong(error.to_string())),
            _ => return Ok((found, false)),
        }
        rest = &rest[values.byte_offset()..];
        if found.len() == MOST_ELEMENTS {
            return Ok((found, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn range_stops_at_the_limit() {
        let read = Cell::new(0);
        // A message of 1 KiB, 50 MiB of them.
        let line = format!(r#"{{"t":1,"id":"a","p":3,"msg":"{}"}},"#, "x".repeat(990));
        let chunks = (0..50 * 1024).map(|i| {
            read.set(read.get() + line.len());
            let start = if i == 0 {
                r#"{"data":[{"ty":"cursor","c":"s=1"},"#
            } else {
                ""
            };
            Ok(format!("{start}{line}"))
        });
        let (text, cut) = collect(stream::iter(chunks)).await.unwrap();
        assert!(read.get() < 9 << 20, "{}", read.get());
        let page = page(&text, cut, true).unwrap();
        assert_eq!((page.entries.len(), page.cut), (MOST_ENTRIES, true));
        assert_eq!(page.before.as_deref(), Some("s=1"));
    }

    thread_local!(static PARSED: Cell<usize> = const { Cell::new(0) });

    struct Counted;

    impl<'de> serde::Deserialize<'de> for Counted {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Counted, D::Error> {
            PARSED.set(PARSED.get() + 1);
            serde::de::IgnoredAny::deserialize(from).map(|_| Counted)
        }
    }

    #[test]
    fn many_short_messages_are_not_all_kept() {
        let text = format!(r#"{{"data":[{}]}}"#, vec!["1"; 200_000].join(","));
        let (found, _) = elements::<Counted>(text.as_bytes()).unwrap();
        assert_eq!(found.len(), PARSED.get());
        assert!(found.len() < MOST_ENTRIES + 10, "{}", found.len());
        for (count, cut) in [(MOST_ENTRIES, false), (MOST_ENTRIES + 1, true)] {
            let lines = vec![r#""x""#; count + 2].join(",");
            let page = page(format!(r#"{{"data":[{lines}]}}"#).as_bytes(), false, false).unwrap();
            assert_eq!((page.entries.len(), page.cut), (MOST_ENTRIES, cut));
        }
    }

    #[test]
    fn a_cut_text_keeps_what_is_whole() {
        let text = br#"{"data":["cursor","one","tw"#;
        let messages = |page: LogPage| -> Vec<String> {
            page.entries
                .into_iter()
                .map(|entry| entry.message)
                .collect()
        };
        assert_eq!(messages(page(text, true, false).unwrap()), ["one"]);
        assert!(page(text, false, false).is_err());
        let whole = br#"{"success":1,"data":["cursor","one","two","end"]}"#;
        assert_eq!(messages(page(whole, false, false).unwrap()), ["one", "two"]);
        for empty in [&br#"{"data":[]}"#[..], br#"{"data":["only a place"]}"#] {
            let page = page(empty, false, false).unwrap();
            assert_eq!((page.entries.len(), page.before), (0, None));
        }
        assert!(page(b"no", false, false).is_err());
        assert!(page(br#"{"data":[1]}"#, false, false).is_err());
    }

    #[test]
    fn a_query_is_an_address() {
        let query = LogQuery {
            level: Some(Level::Error),
            service: Some("pve*&x".into()),
            before: Some("s=1;i=2".into()),
            range: None,
        };
        let new =
            "lastentries=500&endcursor=s%3D1%3Bi%3D2&structured=1&priority=3&service=pve*%26x";
        assert_eq!(address(&query, true, 500).unwrap(), new);
        let old = "lastentries=500&endcursor=s%3D1%3Bi%3D2";
        assert_eq!(address(&query, false, 500).unwrap(), old);
        let range = LogQuery {
            range: Some((1, 2)),
            ..LogQuery::default()
        };
        assert_eq!(
            address(&range, true, 500).unwrap(),
            "since=1&until=2&structured=1"
        );
    }
}
