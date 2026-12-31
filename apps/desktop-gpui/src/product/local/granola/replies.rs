//! Reads Granola's tool replies: meetings as XML fragments, transcripts as text.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Meeting {
    pub id: String,
    pub title: String,
    pub date: String,
    pub people: Vec<(String, String)>,
    pub summary: String,
    pub notes: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Listing {
    Whole(Vec<Meeting>),
    /// Fewer meetings than Granola says there are.
    Partial,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line {
    pub speaker: String,
    pub text: String,
    pub start_ms: Option<u64>,
}

pub(super) fn meetings(reply: &str) -> Listing {
    let Some(at) = reply.find("<meetings_data") else {
        return if reply.trim().to_lowercase().starts_with("no meetings") {
            Listing::Whole(Vec::new())
        } else {
            Listing::Unreadable
        };
    };
    let Some((envelope, closed, mut rest)) = tag(&reply[at..], "meetings_data") else {
        return Listing::Unreadable;
    };
    let mut found = Vec::new();
    while let Some(at) = rest.find("<meeting ") {
        if closed {
            return Listing::Unreadable;
        }
        let Some((attributes, empty, after)) = tag(&rest[at..], "meeting") else {
            return Listing::Unreadable;
        };
        let (body, next) = if empty {
            ("", after)
        } else if let Some(end) = after.find("</meeting>") {
            (&after[..end], &after[end + "</meeting>".len()..])
        } else {
            return Listing::Unreadable;
        };
        rest = next;
        let value = |name: &str| attribute(&attributes, name).unwrap_or_default();
        let id = value("id");
        if id.is_empty() {
            return Listing::Unreadable;
        }
        let summary = child(body, "summary");
        found.push(Meeting {
            id,
            title: value("title"),
            date: attribute(&attributes, "meeting_at").unwrap_or_else(|| value("date")),
            people: people(&child(body, "known_participants")),
            summary: if summary.is_empty() {
                child(body, "enhanced_notes")
            } else {
                summary
            },
            notes: child(body, "private_notes"),
        });
    }
    let counted = attribute(&envelope, "count").map(|count| count.parse() == Ok(found.len()));
    if counted == Some(false)
        || attribute(&envelope, "has_more").as_deref() == Some("true")
        || attribute(&envelope, "next_cursor").is_some_and(|cursor| !cursor.is_empty())
    {
        return Listing::Partial;
    }
    Listing::Whole(found)
}

type Tag<'a> = (Vec<(String, String)>, bool, &'a str);

/// The opening tag's attributes, whether it closes itself, and what follows it. A `>` inside
/// quotes is part of a title.
fn tag<'a>(text: &'a str, name: &str) -> Option<Tag<'a>> {
    let mut rest = text.strip_prefix('<')?.strip_prefix(name)?;
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("/>") {
            return Some((attributes, true, after));
        }
        if let Some(after) = rest.strip_prefix('>') {
            return Some((attributes, false, after));
        }
        let (key, value) = rest.split_once('=')?;
        let quote = value
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let (value, after) = value[1..].split_once(quote)?;
        attributes.push((key.trim().to_owned(), unescape(value)));
        rest = after;
    }
}

fn attribute(attributes: &[(String, String)], name: &str) -> Option<String> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

/// The text of a child element. An element marked empty holds an explanation, not notes.
fn child(body: &str, name: &str) -> String {
    let opening = format!("<{name}");
    let mut from = 0;
    while let Some(at) = body[from..].find(&opening) {
        let start = from + at;
        if let Some((attributes, empty, after)) = tag(&body[start..], name) {
            if empty || attribute(&attributes, "status").as_deref() == Some("empty") {
                return String::new();
            }
            let end = after.rfind(&format!("</{name}>")).unwrap_or(after.len());
            return unescape(after[..end].trim());
        }
        from = start + opening.len();
    }
    String::new()
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// `Ada (note creator) from Acme <ada@example.com>, Bob <bob@example.com>` as names and addresses.
fn people(text: &str) -> Vec<(String, String)> {
    text.split_inclusive('>')
        .filter_map(|person| {
            let person = person.trim_start_matches([',', ' ', '\n', '\r', '\t']);
            let (name, email) = person.split_once('<').unwrap_or((person, ""));
            let name = name.split(" (note creator)").next().unwrap_or(name);
            let name = name.split(" from ").next().unwrap_or(name).trim();
            let email = email.trim_end_matches('>').trim();
            (!name.is_empty() || !email.is_empty()).then(|| (name.to_owned(), email.to_owned()))
        })
        .collect()
}

/// The transcript's lines, with or without `[00:01:23]` in front of the speaker.
pub(super) fn transcript(text: &str) -> Vec<Line> {
    let text = text.trim();
    let text = match text
        .find("<transcript")
        .and_then(|at| tag(&text[at..], "transcript"))
    {
        Some((_, _, after)) => unescape(after.split("</transcript>").next().unwrap_or(after)),
        None => text.to_owned(),
    };
    text.replace(" Me: ", "\nMe: ")
        .replace(" Them: ", "\nThem: ")
        .lines()
        .filter_map(|line| {
            let (start_ms, line) = clock(line.trim());
            let (speaker, text) = line
                .split_once(':')
                .filter(|(speaker, text)| {
                    speaker.chars().count() < 60 && (text.is_empty() || text.starts_with(' '))
                })
                .unwrap_or(("", line));
            let text = text.trim();
            (!text.is_empty()).then(|| Line {
                speaker: speaker.trim().to_owned(),
                text: text.to_owned(),
                start_ms,
            })
        })
        .collect()
}

fn clock(line: &str) -> (Option<u64>, &str) {
    let Some((stamp, rest)) = line.strip_prefix('[').and_then(|line| line.split_once(']')) else {
        return (None, line);
    };
    let seconds = stamp.split(':').try_fold(0u64, |total, part| {
        let part = part.trim().parse::<u64>().ok()?;
        total.checked_mul(60)?.checked_add(part)
    });
    match seconds.and_then(|seconds| seconds.checked_mul(1000)) {
        Some(ms) => (Some(ms), rest.trim_start()),
        None => (None, line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = r#"Shared notes are left out.
<meetings_data from="Jan 27, 2026" to="Feb 4, 2026" count="2">
<meeting id="a1" title="Q1 &amp; Q2 > plan" date="Feb 4, 2026 7:30 PM" captured_by_me="true">
  <known_participants>
  Ada (note creator) from Acme &lt;ada@example.com&gt;,
  Bob from Acme <bob@example.com>
  </known_participants>
  <summary>
## Decisions
- Ship when load < 5
  </summary>
  <private_notes>Ask about price</private_notes>
</meeting>
<meeting id="b2" title="Hiring" meeting_at="2026-01-27T01:04:00.000Z"/>
</meetings_data>"#;

    #[test]
    fn a_meeting_keeps_its_title_people_and_notes() {
        let Listing::Whole(found) = meetings(TWO) else {
            panic!("the list reads whole");
        };
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].title, "Q1 & Q2 > plan");
        assert_eq!(
            found[0].people,
            [
                ("Ada".into(), "ada@example.com".into()),
                ("Bob".into(), "bob@example.com".into())
            ]
        );
        assert_eq!(found[0].summary, "## Decisions\n- Ship when load < 5");
        assert_eq!(found[0].notes, "Ask about price");
        assert_eq!(found[1].date, "2026-01-27T01:04:00.000Z");
    }

    #[test]
    fn a_short_list_is_never_taken_for_the_whole_one() {
        assert_eq!(
            meetings(&TWO.replace(r#"count="2""#, r#"count="3""#)),
            Listing::Partial
        );
        assert_eq!(
            meetings(&TWO.replace(r#"count="2""#, r#"count="2" has_more="true""#)),
            Listing::Partial
        );
        assert_eq!(
            meetings(TWO.split("</meeting>").next().unwrap()),
            Listing::Unreadable
        );
        assert_eq!(meetings("Something went wrong"), Listing::Unreadable);
        assert_eq!(meetings("No meetings found."), Listing::Whole(vec![]));
        assert_eq!(
            meetings(r#"<meetings_data count="0"/>"#),
            Listing::Whole(vec![])
        );
    }

    #[test]
    fn an_empty_summary_does_not_import_its_explanation() {
        let reply = r#"<meetings_data count="1"><meeting id="a" title="T" date=""><summary status="empty">No summary yet</summary></meeting></meetings_data>"#;
        let Listing::Whole(found) = meetings(reply) else {
            panic!("the list reads whole");
        };
        assert_eq!(found[0].summary, "");
    }

    #[test]
    fn transcripts_read_with_and_without_times() {
        let timed =
            transcript("<transcript meeting_id=\"a\">\n[00:01:23] Jane: Ready: yes\n</transcript>");
        assert_eq!(
            timed,
            [Line {
                speaker: "Jane".into(),
                text: "Ready: yes".into(),
                start_ms: Some(83_000)
            }]
        );
        let plain = transcript("Me: Hello there. Them: Hi. Me: At 10:30 then?");
        assert_eq!(plain.len(), 3);
        assert_eq!(
            (plain[1].speaker.as_str(), plain[1].text.as_str()),
            ("Them", "Hi.")
        );
        assert_eq!(plain[2].text, "At 10:30 then?");
        assert_eq!(transcript("We meet at 10:30 today")[0].speaker, "");
        assert!(transcript("  ").is_empty());
    }
}
