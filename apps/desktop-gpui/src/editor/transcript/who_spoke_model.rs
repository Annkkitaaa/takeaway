use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line<'a> {
    pub label: &'a str,
    pub human_id: Option<&'a str>,
    pub channel: u8,
    pub speaker_index: Option<i32>,
    pub is_you: bool,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub label: String,
    pub human_id: Option<String>,
    pub channel: u8,
    pub speaker_index: Option<i32>,
    /// Which lines are this voice's, in order.
    pub lines: Vec<usize>,
    pub turns: Vec<Turn>,
    pub speaking_ms: i64,
    pub is_you: bool,
    pub named: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub x: f32,
    pub height: f32,
    pub on: bool,
}

#[derive(Hash, PartialEq, Eq)]
enum SpeakerKey {
    Human(String),
    Anonymous(u8, Option<i32>, String),
}

fn default_speaker_label(label: &str) -> bool {
    match label.strip_prefix("Speaker ") {
        Some(number) => !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()),
        None => false,
    }
}

pub fn voices(lines: &[Line]) -> Vec<Voice> {
    let mut out: Vec<Voice> = Vec::new();
    let mut seen: HashMap<SpeakerKey, usize> = HashMap::new();
    for (position, line) in lines.iter().enumerate() {
        // Human ids group across channels; anonymous rows need their whole tuple.
        let key = match line.human_id {
            Some(id) => SpeakerKey::Human(id.to_owned()),
            None => SpeakerKey::Anonymous(line.channel, line.speaker_index, line.label.to_owned()),
        };
        let existing = seen.get(&key).copied();
        let index = match existing {
            Some(index) => index,
            None => {
                let index = out.len();
                out.push(Voice {
                    label: line.label.to_owned(),
                    human_id: line.human_id.map(str::to_owned),
                    channel: line.channel,
                    speaker_index: line.speaker_index,
                    lines: Vec::new(),
                    turns: Vec::new(),
                    speaking_ms: 0,
                    is_you: line.is_you,
                    named: line.human_id.is_some()
                        || line.is_you
                        || !default_speaker_label(line.label),
                });
                seen.insert(key, index);
                index
            }
        };
        let voice = &mut out[index];
        voice.lines.push(position);
        voice.is_you = voice.is_you || line.is_you;
        voice.named =
            voice.human_id.is_some() || voice.is_you || !default_speaker_label(&voice.label);
        if line.end_ms > line.start_ms {
            voice.turns.push(Turn {
                start_ms: line.start_ms,
                end_ms: line.end_ms,
            });
            let duration = line.end_ms.saturating_sub(line.start_ms);
            voice.speaking_ms = voice.speaking_ms.saturating_add(duration);
        }
    }
    out
}

pub fn longest_turn(voice: &Voice) -> Option<Turn> {
    let mut best: Option<Turn> = None;
    let mut best_ms: i64 = 0;
    for &turn in &voice.turns {
        let length = turn.end_ms.saturating_sub(turn.start_ms);
        if best.is_none() || length > best_ms {
            best = Some(turn);
            best_ms = length;
        }
    }
    best
}

pub fn minutes_label(ms: i64) -> String {
    if ms < 60_000 {
        return "<1 min".to_string();
    }
    let minutes = ms / 60_000;
    let remainder = ms % 60_000;
    let rounded = minutes + if remainder >= 30_000 { 1 } else { 0 };
    format!("{} min", rounded)
}

pub fn time_marks(total_ms: i64) -> [String; 4] {
    // Whole minutes would repeat themselves on a shorter meeting.
    if total_ms < 3 * 60_000 {
        return [0, total_ms / 3, total_ms / 3 * 2, total_ms].map(|ms| {
            let seconds = ms / 1_000;
            format!("{}:{:02}", seconds / 60, seconds % 60)
        });
    }
    let minutes = |ms: i64| ((ms + 30_000) / 60_000).to_string();
    [
        "0".to_string(),
        minutes(total_ms / 3),
        minutes(total_ms / 3 * 2),
        minutes_label(total_ms),
    ]
}

fn push_initial(out: &mut String, word: &str) {
    if let Some(first) = word.chars().next() {
        out.extend(first.to_uppercase());
    }
}

pub fn initials(name: &str) -> String {
    let mut out = String::new();
    let mut words = name.split_whitespace();
    if let Some(first) = words.next() {
        push_initial(&mut out, first);
        let mut last = None;
        for word in words {
            last = Some(word);
        }
        if let Some(last) = last {
            push_initial(&mut out, last);
        }
    }
    out
}

fn bar_height(index: usize) -> f32 {
    // Fixed per bar, so nothing moves between frames; mixed twice, or neighbours form a staircase.
    let mut hash = (index as u32).wrapping_mul(0x9e37_79b1);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x85eb_ca77);
    hash ^= hash >> 13;
    let spread = hash & 0xffff;
    // Whole points, so every edge lands on a pixel.
    (5.0 + (spread as f32 / 65_535.0) * 11.0).round()
}

pub fn bars(turns: &[Turn], total_ms: i64, width: f32) -> Vec<Bar> {
    if total_ms <= 0 || !width.is_finite() || width < 2.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut turn_index = 0usize;
    let total_f = total_ms as f64;
    let width_f = width as f64;
    let mut index = 0usize;
    loop {
        let x = (index as f32) * 4.0;
        if x + 2.0 > width {
            break;
        }
        let start = (x as f64 / width_f) * total_f;
        let end = ((x + 4.0) as f64 / width_f) * total_f;
        // A monotonic pointer keeps this linear because turns and bars are both ordered.
        while turn_index < turns.len() {
            let turn = turns[turn_index];
            if turn.end_ms <= turn.start_ms || (turn.end_ms as f64) <= start {
                turn_index += 1;
            } else {
                break;
            }
        }
        let on = match turns.get(turn_index) {
            Some(turn) => (turn.start_ms as f64) < end && (turn.end_ms as f64) > start,
            None => false,
        };
        out.push(Bar {
            x,
            // Off bars stay flat so gaps read differently from speech.
            height: if on { bar_height(index) } else { 2.0 },
            on,
        });
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line<'a>(
        label: &'a str,
        human_id: Option<&'a str>,
        channel: u8,
        speaker_index: Option<i32>,
        is_you: bool,
        start_ms: i64,
        end_ms: i64,
    ) -> Line<'a> {
        Line {
            label,
            human_id,
            channel,
            speaker_index,
            is_you,
            start_ms,
            end_ms,
        }
    }

    fn one_voice(turns: Vec<Turn>) -> Voice {
        Voice {
            label: "Speaker 1".to_string(),
            human_id: None,
            channel: 0,
            speaker_index: Some(0),
            lines: vec![0],
            turns,
            speaking_ms: 0,
            is_you: false,
            named: false,
        }
    }

    #[test]
    fn voices_group_in_first_seen_order_and_add_only_valid_time() {
        let lines = [
            line("Speaker 1", Some("h1"), 0, Some(0), false, 0, 1_000),
            line("Speaker 2", Some("h1"), 1, Some(2), false, 1_500, 2_500),
            line("Speaker 1", None, 0, Some(0), false, 3_000, 5_000),
            line("Speaker 1", None, 0, Some(0), false, 5_500, 6_000),
            line("Speaker 2", None, 0, Some(1), false, 7_000, 9_000),
            line("Speaker 2", None, 0, Some(1), false, 9_500, 9_500),
            line("Speaker 1", Some("h1"), 0, Some(0), false, 10_000, 12_000),
        ];
        let got = voices(&lines);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].human_id.as_deref(), Some("h1"));
        assert_eq!(got[0].label, "Speaker 1");
        assert_eq!(got[0].channel, 0);
        assert_eq!(got[0].speaker_index, Some(0));
        assert_eq!(got[0].lines, [0, 1, 6]);
        assert_eq!(got[0].turns.len(), 3);
        assert_eq!(
            got[0].turns[0],
            Turn {
                start_ms: 0,
                end_ms: 1_000
            }
        );
        assert_eq!(
            got[0].turns[1],
            Turn {
                start_ms: 1_500,
                end_ms: 2_500
            }
        );
        assert_eq!(
            got[0].turns[2],
            Turn {
                start_ms: 10_000,
                end_ms: 12_000
            }
        );
        assert_eq!(got[0].speaking_ms, 4_000);
        assert_eq!(got[1].lines, [2, 3]);
        assert_eq!(got[1].turns.len(), 2);
        assert_eq!(got[1].speaking_ms, 2_500);
        assert_eq!(got[2].lines, [4, 5]);
        assert_eq!(got[2].turns.len(), 1);
        assert_eq!(got[2].speaking_ms, 2_000);
    }

    #[test]
    fn named_is_true_for_human_id_you_or_a_real_name() {
        let lines = [
            line("Speaker 12", None, 0, Some(0), false, 0, 10),
            line("Speaker Jones", None, 0, Some(1), false, 10, 20),
            line("Speaker 1", Some("h2"), 1, Some(0), false, 20, 30),
            line("Speaker 1", None, 0, Some(2), true, 30, 40),
            line("Speaker 0", None, 0, Some(3), false, 40, 50),
            line("Speaker 12x", None, 0, Some(4), false, 50, 60),
        ];
        let got = voices(&lines);
        assert!(!got[0].named);
        assert!(got[1].named);
        assert!(got[2].named);
        assert!(got[3].named);
        assert!(!got[4].named);
        assert!(got[5].named);
    }

    #[test]
    fn longest_turn_returns_the_first_of_equal_lengths() {
        let voice = one_voice(vec![
            Turn {
                start_ms: 0,
                end_ms: 1_000,
            },
            Turn {
                start_ms: 2_000,
                end_ms: 5_000,
            },
            Turn {
                start_ms: 5_000,
                end_ms: 8_000,
            },
            Turn {
                start_ms: 9_000,
                end_ms: 10_000,
            },
        ]);
        assert_eq!(
            longest_turn(&voice),
            Some(Turn {
                start_ms: 2_000,
                end_ms: 5_000
            })
        );
        assert_eq!(longest_turn(&one_voice(Vec::new())), None);
    }

    #[test]
    fn minutes_label_switches_at_a_minute_and_rounds() {
        assert_eq!(minutes_label(0), "<1 min");
        assert_eq!(minutes_label(59_999), "<1 min");
        assert_eq!(minutes_label(60_000), "1 min");
        assert_eq!(minutes_label(89_999), "1 min");
        assert_eq!(minutes_label(90_000), "2 min");
        assert_eq!(minutes_label(720_000), "12 min");
    }

    #[test]
    fn time_marks_show_zero_thirds_and_the_end() {
        let expected = [
            "0".to_string(),
            "8".to_string(),
            "16".to_string(),
            "24 min".to_string(),
        ];
        assert_eq!(time_marks(24 * 60_000), expected);
        assert_eq!(time_marks(90_000), ["0:00", "0:30", "1:00", "1:30"]);
    }

    #[test]
    fn initials_use_first_and_last_words_in_uppercase() {
        assert_eq!(initials("Priya Shah"), "PS");
        assert_eq!(initials("madonna"), "M");
        assert_eq!(initials(""), "");
        assert_eq!(initials("  priya   luc   shah  "), "PS");
    }

    #[test]
    fn bars_are_on_exactly_where_the_voice_speaks() {
        let turns = [
            Turn {
                start_ms: 0,
                end_ms: 800,
            },
            Turn {
                start_ms: 2_400,
                end_ms: 4_000,
            },
        ];
        let got = bars(&turns, 8_000, 40.0);
        assert_eq!(got.len(), 10);
        for (index, bar) in got.iter().enumerate() {
            assert_eq!(bar.x, index as f32 * 4.0);
        }
        let on: Vec<bool> = got.iter().map(|bar| bar.on).collect();
        assert_eq!(
            on,
            vec![
                true, false, false, true, true, false, false, false, false, false
            ]
        );
        for bar in got.iter().filter(|bar| !bar.on) {
            assert_eq!(bar.height, 2.0);
        }
    }

    #[test]
    fn bar_heights_are_in_range_and_stable_across_calls() {
        let turns = [
            Turn {
                start_ms: 0,
                end_ms: 3_000,
            },
            Turn {
                start_ms: 4_000,
                end_ms: 7_000,
            },
        ];
        let first = bars(&turns, 8_000, 40.0);
        let second = bars(&turns, 8_000, 40.0);
        assert_eq!(first, second);
        let mut saw_on = false;
        for bar in &first {
            if bar.on {
                saw_on = true;
                assert!(bar.height >= 5.0);
                assert!(bar.height <= 16.0);
            } else {
                assert_eq!(bar.height, 2.0);
            }
        }
        assert!(saw_on);
    }

    #[test]
    fn neighbouring_bars_do_not_step_down_like_a_staircase() {
        let heights: Vec<f32> = (0..120).map(bar_height).collect();
        let longest_slope = heights
            .windows(2)
            .map(|pair| pair[1] < pair[0])
            .fold((0, 0), |(longest, run), down| {
                let run = if down { run + 1 } else { 0 };
                (longest.max(run), run)
            })
            .0;
        assert!(longest_slope <= 4, "{longest_slope} bars fall in a row");
        let up = heights.windows(2).filter(|pair| pair[1] > pair[0]).count();
        assert!((45..=75).contains(&up), "{up} of 119 bars rise");
    }

    #[test]
    fn a_turn_touching_the_very_end_lights_the_last_bar() {
        let turns = [Turn {
            start_ms: 7_500,
            end_ms: 8_000,
        }];
        let got = bars(&turns, 8_000, 40.0);
        assert_eq!(got.len(), 10);
        assert!(got[9].on);
        assert!(!got[8].on);
    }
}
