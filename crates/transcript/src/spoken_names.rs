//! Names for unnamed voices, from what was said: "Hi, Priya here", or "Thanks, Karan" answered by
//! a voice nobody has named. Suggestions only: a person confirms each before it is used.
//!
//! shortcut: the phrases are English; an invited name spoken to someone works in any language that
//! sets it off with commas. Add phrases per language when people ask.

/// One turn of the transcript: which voice spoke, and what it said.
pub struct SpokenTurn<'a> {
    pub speaker: usize,
    pub text: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameSuggestion {
    pub speaker: usize,
    /// The invited person's full name, or the name as it was said.
    pub name: String,
    pub invited: bool,
    /// The turn the name was heard in.
    pub turn: usize,
}

/// Capitalised words that follow a greeting or open a sentence without being anyone's name.
const NOT_NAMES: &[&str] = &[
    "a",
    "again",
    "all",
    "and",
    "anyone",
    "back",
    "both",
    "but",
    "buddy",
    "day",
    "dude",
    "everybody",
    "everyone",
    "folks",
    "for",
    "friend",
    "friends",
    "from",
    "god",
    "good",
    "great",
    "guys",
    "hello",
    "hey",
    "hi",
    "i",
    "i'll",
    "i'm",
    "it's",
    "just",
    "let's",
    "man",
    "mate",
    "no",
    "nobody",
    "nothing",
    "now",
    "ok",
    "okay",
    "one",
    "out",
    "over",
    "please",
    "right",
    "sir",
    "so",
    "somebody",
    "someone",
    "sorry",
    "sure",
    "team",
    "thank",
    "thanks",
    "that",
    "that's",
    "the",
    "there",
    "they",
    "this",
    "to",
    "very",
    "we",
    "well",
    "what",
    "who",
    "yeah",
    "yes",
    "you",
    "your",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "english",
    "hindi",
];

struct Word<'a> {
    text: &'a str,
    /// A comma or the end of a sentence follows, or the turn ends.
    pause_after: bool,
    pause_before: bool,
}

fn words(text: &str) -> Vec<Word<'_>> {
    let mut pause_before = true;
    let mut words: Vec<Word<'_>> = Vec::new();
    for raw in text.split_whitespace() {
        let pause_after = raw.ends_with([',', '.', '!', '?', ';', ':', '…']);
        let text = raw.trim_matches(|character: char| !character.is_alphanumeric());
        if !text.is_empty() {
            words.push(Word {
                text,
                pause_after,
                pause_before,
            });
            pause_before = pause_after;
        } else {
            pause_before = true;
        }
    }
    if let Some(last) = words.last_mut() {
        last.pause_after = true;
    }
    words
}

fn same(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// The invited person a spoken word names. Two invited people sharing it name nobody.
fn invited_name<'a>(word: &str, invited: &'a [String]) -> Option<&'a str> {
    let mut matches = invited.iter().filter(|name| {
        name.split_whitespace()
            .any(|part| part.chars().count() > 1 && same(part, word))
    });
    let name = matches.next()?;
    matches.next().is_none().then_some(name.as_str())
}

/// Whether a word nobody was invited under still reads as a name.
fn looks_like_name(word: &str) -> bool {
    word.chars().count() > 1
        && word.chars().next().is_some_and(char::is_uppercase)
        && !word.chars().all(char::is_uppercase)
        && word.chars().all(char::is_alphabetic)
        && !NOT_NAMES.iter().any(|other| same(other, word))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    /// The voice said its own name.
    Own,
    /// Someone was thanked: the voice before or after.
    Thanked,
    /// Someone was spoken to: the voice after.
    Called,
}

fn heard(text: &str, invited: &[String]) -> Vec<(Heard, String, bool)> {
    let words = words(text);
    let before = |index: usize, phrase: &[&str]| {
        index >= phrase.len()
            && phrase
                .iter()
                .zip(&words[index - phrase.len()..index])
                .all(|(expected, word)| same(expected, word.text))
    };
    let mut found = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let known = invited_name(word.text, invited);
        if known.is_none() && !looks_like_name(word.text) {
            continue;
        }
        // "Priya Shah here": the surname sits between the first name and what follows it.
        let mut last = index;
        while let Some(name) = known
            && let Some(next) = words.get(last + 1)
            && !words[last].pause_after
            && name.split_whitespace().any(|part| same(part, next.text))
        {
            last += 1;
        }
        let here = words[index].pause_before
            && !words[last].pause_after
            && words
                .get(last + 1)
                .is_some_and(|next| same(next.text, "here") && next.pause_after);
        let own = here
            || before(index, &["my", "name", "is"])
            || (known.is_some()
                && words[last].pause_after
                && (before(index, &["i'm"])
                    || before(index, &["i", "am"])
                    || before(index, &["this", "is"])));
        let heard = if own {
            Heard::Own
        } else if before(index, &["thanks"]) || before(index, &["thank", "you"]) {
            Heard::Thanked
        } else if ["hi", "hey", "hello", "welcome"]
            .iter()
            .any(|greeting| before(index, &[greeting]))
            || (known.is_some() && word.pause_before && words[last].pause_after)
        {
            Heard::Called
        } else {
            continue;
        };
        let name = known.unwrap_or(word.text).to_owned();
        if !found
            .iter()
            .any(|(kind, other, _)| *kind == heard && *other == name)
        {
            found.push((heard, name, known.is_some()));
        }
    }
    found
}

/// Suggests a name for each voice in `unnamed` that the words point to and nothing contradicts.
/// `taken` holds names already in use, the owner's included: they are never suggested again.
pub fn suggest_spoken_names(
    turns: &[SpokenTurn<'_>],
    unnamed: &[usize],
    invited: &[String],
    taken: &[String],
) -> Vec<NameSuggestion> {
    let is_taken = |name: &str| {
        taken.iter().any(|other| {
            same(other, name)
                || (!name.contains(' ') && other.split_whitespace().any(|part| same(part, name)))
        })
    };
    let heard: Vec<(usize, Heard, String, bool)> = turns
        .iter()
        .enumerate()
        .flat_map(|(turn, spoken)| {
            heard(spoken.text, invited)
                .into_iter()
                .map(move |(kind, name, invited)| (turn, kind, name, invited))
        })
        .filter(|(_, _, name, _)| !is_taken(name))
        .collect();

    let mut suggestions: Vec<NameSuggestion> = Vec::new();
    // What a voice says about itself settles first; it narrows who a thank-you was for.
    for own in [true, false] {
        let settled = suggestions.clone();
        let mut claims: Vec<NameSuggestion> = Vec::new();
        for (turn, kind, name, invited) in &heard {
            if (*kind == Heard::Own) != own || settled.iter().any(|other| other.name == *name) {
                continue;
            }
            let speaker = turns[*turn].speaker;
            let after = turns[turn + 1..]
                .iter()
                .map(|next| next.speaker)
                .find(|next| *next != speaker);
            let earlier = turns[..*turn]
                .iter()
                .rev()
                .map(|next| next.speaker)
                .find(|next| *next != speaker);
            let mut voices = match kind {
                Heard::Own => vec![speaker],
                Heard::Called => after.into_iter().collect(),
                Heard::Thanked => after.into_iter().chain(earlier).collect(),
            };
            voices.retain(|voice| {
                unnamed.contains(voice) && !settled.iter().any(|other| other.speaker == *voice)
            });
            voices.dedup();
            if let [voice] = voices[..] {
                claims.push(NameSuggestion {
                    speaker: voice,
                    name: name.clone(),
                    invited: *invited,
                    turn: *turn,
                });
            }
        }
        for claim in &claims {
            let clashes = claims
                .iter()
                .any(|other| (other.speaker == claim.speaker) != (other.name == claim.name));
            if !clashes
                && !suggestions
                    .iter()
                    .any(|other| other.speaker == claim.speaker)
            {
                suggestions.push(claim.clone());
            }
        }
    }
    suggestions.sort_by_key(|suggestion| suggestion.speaker);
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(
        turns: &[(usize, &str)],
        unnamed: &[usize],
        invited: &[&str],
    ) -> Vec<(usize, String, bool)> {
        let turns: Vec<_> = turns
            .iter()
            .map(|(speaker, text)| SpokenTurn {
                speaker: *speaker,
                text,
            })
            .collect();
        let invited: Vec<_> = invited.iter().map(|name| name.to_string()).collect();
        suggest_spoken_names(&turns, unnamed, &invited, &["Sam Owner".into()])
            .into_iter()
            .map(|suggestion| (suggestion.speaker, suggestion.name, suggestion.invited))
            .collect()
    }

    #[test]
    fn an_invited_voice_and_one_not_on_the_invite_are_both_named() {
        let turns = [
            (
                0,
                "Hi both, thanks for joining. Let's settle the launch plan today.",
            ),
            (
                1,
                "Hi, Priya here. I went through the beta feedback last night.",
            ),
            (
                0,
                "Great. Thanks, Karan, for jumping in at the last minute.",
            ),
            (2, "No problem, I can take it."),
        ];
        assert_eq!(
            names(&turns, &[1, 2], &["Priya Shah"]),
            vec![(1, "Priya Shah".into(), true), (2, "Karan".into(), false)]
        );
    }

    #[test]
    fn a_thank_you_that_could_be_for_two_voices_names_neither() {
        let turns = [
            (1, "That is the update."),
            (0, "Thanks, Karan."),
            (2, "My turn then."),
        ];
        assert_eq!(names(&turns, &[1, 2], &[]), vec![]);
    }

    #[test]
    fn a_question_to_an_invited_person_names_the_voice_that_answers() {
        let turns = [
            (0, "Mei, can you share the numbers?"),
            (1, "Sure, one second."),
        ];
        assert_eq!(
            names(&turns, &[1], &["Mei Lin", "Arjun Rao"]),
            vec![(1, "Mei Lin".into(), true)]
        );
    }

    #[test]
    fn talking_about_someone_names_nobody() {
        let turns = [
            (0, "I asked Priya about it and Karan agreed."),
            (
                1,
                "This is Great news. Nothing here. Hi Everyone, thanks Monday works.",
            ),
            (0, "I'm Indian, and right here."),
        ];
        assert_eq!(names(&turns, &[0, 1], &["Priya Shah"]), vec![]);
    }

    #[test]
    fn a_name_two_voices_claim_and_a_voice_with_two_names_stay_unnamed() {
        assert_eq!(
            names(
                &[(1, "Priya here."), (2, "Priya here.")],
                &[1, 2],
                &["Priya Shah"]
            ),
            vec![]
        );
        assert_eq!(
            names(
                &[(1, "Priya here."), (1, "Mei here.")],
                &[1],
                &["Priya Shah", "Mei Lin"]
            ),
            vec![]
        );
    }

    #[test]
    fn shared_first_names_the_owner_and_named_voices_are_left_alone() {
        assert_eq!(
            names(&[(1, "Alex here.")], &[1], &["Alex Kim", "Alex Rao"]).len(),
            1
        );
        assert!(!names(&[(1, "Alex here.")], &[1], &["Alex Kim", "Alex Rao"])[0].2);
        assert_eq!(names(&[(0, "Hi Sam."), (1, "Hello.")], &[1], &[]), vec![]);
        assert_eq!(names(&[(1, "Priya here.")], &[], &["Priya Shah"]), vec![]);
    }

    #[test]
    fn full_names_are_heard_whole() {
        let turns = [
            (1, "Hello, this is Priya Shah. Can you hear me?"),
            (2, "Arjun Rao here."),
        ];
        assert_eq!(
            names(&turns, &[1, 2], &["Priya Shah", "Arjun Rao"]),
            vec![
                (1, "Priya Shah".into(), true),
                (2, "Arjun Rao".into(), true)
            ]
        );
    }
}
