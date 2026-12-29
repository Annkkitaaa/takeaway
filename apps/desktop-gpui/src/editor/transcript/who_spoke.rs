//! "Who spoke when": one row per voice above the finished transcript, with the names the
//! invite and the conversation suggest. Nothing is saved until the button is pressed.

use std::collections::HashMap;

use gpui::{
    AnyElement, Bounds, Context, Hsla, Window, canvas, div, point, prelude::*, px, rgb, size, svg,
};
use takeaway_transcript::{
    ChannelProfile, NameSuggestion, RenderTranscriptHuman, SpokenTurn, suggest_spoken_names,
};

use super::who_spoke_model::{
    Line, Turn, Voice, bars, initials, longest_turn, minutes_label, time_marks, voices,
};
use super::{Row, TranscriptView, button, sentence_lines, speakers};
use crate::i18n::{t, tf};
use crate::meeting::store::{SpeakerAssignment, SpeakerScope, TranscriptStore};
use crate::ui::a11y::Accessible;
use crate::ui::theme::{MEDIUM, SERIF_WEIGHT, Theme, radius, serif_font, tabular_figures};

const UNSURE: usize = 5;
/// Light and Night, you first, then the others in the order they speak, then unsure voices.
const VOICE_COLORS: [(u32, u32); 6] = [
    (0x4a5a9a, 0x9aa8dc),
    (0xa8432b, 0xe59c86),
    (0x2f7048, 0x8fcaa5),
    (0x8a5c10, 0xe0b566),
    (0x7b3f74, 0xd3a0cc),
    (0x6b6259, 0xa8a8ad),
];

#[derive(Default)]
pub(super) struct WhoSpoke {
    people: Vec<Person>,
    /// The voice colour of each segment, by its id.
    colors: HashMap<String, usize>,
    total_ms: i64,
}

struct Person {
    voice: Voice,
    suggestion: Option<NameSuggestion>,
    /// The invited person the suggestion means.
    suggested_human: Option<String>,
    on_invite: bool,
    color: usize,
    play: Option<Turn>,
    segments: Vec<String>,
    sentences: Vec<(i64, String)>,
}

impl Person {
    fn name(&self) -> &str {
        self.suggestion
            .as_ref()
            .map_or(&self.voice.label, |suggestion| &suggestion.name)
    }
}

fn is_dark(colors: &Theme) -> bool {
    colors.card.l < 0.5
}

pub(super) fn voice_color(index: usize, colors: &Theme) -> Hsla {
    let (light, night) = VOICE_COLORS[index.min(UNSURE)];
    rgb(if is_dark(colors) { night } else { light }).into()
}

fn line<'a>(row: &'a Row, self_human: Option<&str>) -> Line<'a> {
    let human_id = row.key.speaker_human_id.as_deref();
    let numbered = row.label.starts_with("Speaker ");
    Line {
        label: &row.label,
        human_id,
        channel: row.key.channel as u8,
        speaker_index: row.key.speaker_index,
        // Several people can share one microphone; only the voice labelled as the owner is you.
        is_you: match human_id {
            Some(id) => self_human == Some(id),
            None => row.key.channel == ChannelProfile::DirectMic && !numbered,
        },
        start_ms: row.words.first().map_or(row.start_ms, |word| word.start_ms),
        end_ms: row.words.last().map_or(row.start_ms, |word| word.end_ms),
    }
}

pub(super) fn analyse(
    rows: &[Row],
    invited: &[RenderTranscriptHuman],
    self_human: Option<&str>,
    owner_name: Option<&str>,
) -> WhoSpoke {
    let lines: Vec<Line> = rows.iter().map(|row| line(row, self_human)).collect();
    let voices = voices(&lines);
    let mut speakers = vec![0; rows.len()];
    for (index, voice) in voices.iter().enumerate() {
        for &position in &voice.lines {
            speakers[position] = index;
        }
    }
    let turns: Vec<SpokenTurn> = rows
        .iter()
        .zip(&speakers)
        .map(|(row, &speaker)| SpokenTurn {
            speaker,
            text: &row.text,
        })
        .collect();
    let unnamed: Vec<usize> = (0..voices.len())
        .filter(|&index| !voices[index].named)
        .collect();
    let without_voice: Vec<&RenderTranscriptHuman> = invited
        .iter()
        .filter(|human| {
            self_human != Some(human.human_id.as_str())
                && !voices
                    .iter()
                    .any(|voice| voice.human_id.as_ref() == Some(&human.human_id))
        })
        .collect();
    let names: Vec<String> = without_voice
        .iter()
        .map(|human| human.name.clone())
        .collect();
    let taken: Vec<String> = voices
        .iter()
        .filter(|voice| voice.named)
        .map(|voice| voice.label.clone())
        .chain(owner_name.map(str::to_owned))
        .collect();
    let mut suggestions = suggest_spoken_names(&turns, &unnamed, &names, &taken);

    let mut next_color = 0;
    let people: Vec<Person> = voices
        .into_iter()
        .enumerate()
        .map(|(index, voice)| {
            let suggestion = suggestions
                .iter()
                .position(|suggestion| suggestion.speaker == index)
                .map(|found| suggestions.swap_remove(found));
            let color = if voice.is_you {
                0
            } else if voice.named || suggestion.is_some() {
                next_color += 1;
                1 + (next_color - 1) % (UNSURE - 1)
            } else {
                UNSURE
            };
            let suggested_human = suggestion
                .as_ref()
                .filter(|suggestion| suggestion.invited)
                .and_then(|suggestion| {
                    without_voice
                        .iter()
                        .find(|human| human.name == suggestion.name)
                })
                .map(|human| human.human_id.clone());
            let play = suggestion
                .as_ref()
                // A name can be heard in someone else's turn; play this voice, not theirs.
                .filter(|suggestion| voice.lines.contains(&suggestion.turn))
                .map(|suggestion| &lines[suggestion.turn])
                .map(|line| Turn {
                    start_ms: line.start_ms,
                    end_ms: line.end_ms,
                })
                .or_else(|| longest_turn(&voice));
            Person {
                on_invite: suggested_human.is_some()
                    || invited
                        .iter()
                        .any(|human| voice.human_id.as_ref() == Some(&human.human_id)),
                segments: voice
                    .lines
                    .iter()
                    .map(|&position| rows[position].id.clone())
                    .collect(),
                sentences: voice
                    .lines
                    .iter()
                    .flat_map(|&position| {
                        let words = &rows[position].words;
                        sentence_lines(words).into_iter().map(move |range| {
                            let words = &words[range];
                            let text: Vec<&str> =
                                words.iter().map(|word| word.text.trim()).collect();
                            (words[0].start_ms, text.join(" "))
                        })
                    })
                    .collect(),
                voice,
                suggestion,
                suggested_human,
                color,
                play,
            }
        })
        .collect();
    WhoSpoke {
        colors: people
            .iter()
            .flat_map(|person| {
                person
                    .segments
                    .iter()
                    .map(|segment| (segment.clone(), person.color))
            })
            .collect(),
        people,
        total_ms: lines.iter().map(|line| line.end_ms).max().unwrap_or(0),
    }
}

fn card_visible(live: bool, editing: bool, read_only: bool, dismissed: bool, names: usize) -> bool {
    !live && !editing && !read_only && !dismissed && names > 0
}

fn avatar(letters: String, color: Hsla, on_color: Hsla) -> impl IntoElement {
    div()
        .size(px(52.))
        .flex_shrink_0()
        .rounded(radius::ROUND)
        .border_2()
        .border_color(color)
        .p(px(2.))
        .child(
            div()
                .size_full()
                .rounded(radius::ROUND)
                .bg(color)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(15.))
                .font_weight(MEDIUM)
                .text_color(on_color)
                .child(letters),
        )
}

/// The whole meeting from left to right, raised where this voice speaks.
fn wave(
    turns: Vec<Turn>,
    total_ms: i64,
    at: Option<i64>,
    color: Hsla,
    colors: Theme,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let middle = bounds.origin.y + bounds.size.height / 2.;
            let mut paint = |x: f32, width: f32, height: f32, color: Hsla| {
                window.paint_quad(radius::pill_fill(
                    Bounds::new(
                        point(bounds.origin.x + px(x), middle - px(height / 2.)),
                        size(px(width), px(height)),
                    ),
                    color,
                ));
            };
            for bar in bars(&turns, total_ms, width) {
                paint(
                    bar.x,
                    2.5,
                    bar.height,
                    if bar.on { color } else { colors.border },
                );
            }
            if let Some(ms) = at {
                let share = (ms as f64 / total_ms.max(1) as f64).clamp(0., 1.) as f32;
                paint(share * (width - 2.), 2., 36., colors.foreground);
            }
        },
    )
    .w_full()
    .h(px(30.))
}

impl TranscriptView {
    pub(super) fn voice_color_of(&self, segment: &str) -> Option<usize> {
        self.who_spoke.colors.get(segment).copied()
    }

    fn suggested_names(&self) -> usize {
        self.who_spoke
            .people
            .iter()
            .filter(|person| person.suggestion.is_some())
            .count()
    }

    pub(super) fn who_spoke_visible(&self) -> bool {
        card_visible(
            self.was_live,
            self.edit_mode,
            self.read_only,
            self.who_spoke_dismissed,
            self.suggested_names(),
        )
    }

    fn name_voice(&mut self, segment: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows().iter().find(|row| row.id == segment) {
            let targets = speakers::Target::for_row(row, &self.word_transcripts, None);
            self.open_picker(segment, targets, window, cx);
        }
    }

    fn use_suggested_names(&mut self, cx: &mut Context<Self>) {
        if self.who_spoke_saving || self.read_only {
            return;
        }
        let rows: HashMap<String, Row> = self
            .rows()
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let mut jobs = Vec::new();
        for person in &self.who_spoke.people {
            let Some(suggestion) = &person.suggestion else {
                continue;
            };
            let (human_id, new_name) = match &person.suggested_human {
                Some(id) => (id.clone(), None),
                None => (
                    uuid::Uuid::new_v4().to_string(),
                    Some(suggestion.name.clone()),
                ),
            };
            let assignments: Vec<SpeakerAssignment> = person
                .segments
                .iter()
                .filter_map(|segment| rows.get(segment))
                .flat_map(|row| speakers::Target::for_row(row, &self.word_transcripts, None))
                .filter_map(|target| {
                    Some(SpeakerAssignment {
                        transcript_id: target.transcript().clone(),
                        anchor: target.word_ids().first()?.clone(),
                        human_id: human_id.clone(),
                        scope: SpeakerScope::Segment {
                            word_ids: target.word_ids().to_vec(),
                        },
                    })
                })
                .collect();
            if !assignments.is_empty() {
                jobs.push((assignments, new_name));
            }
        }
        if jobs.is_empty() {
            return;
        }
        self.who_spoke_saving = true;
        cx.notify();
        let store = TranscriptStore(self.runtime.clone());
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let mut failure = None;
            for (assignments, new_name) in jobs {
                let reply = store.assign_participants(session.clone(), assignments, None, new_name);
                if let Err(error) = async { reply?.receive().await }.await {
                    failure = Some(format!("Speaker not assigned: {error}"));
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.who_spoke_saving = false;
                if failure.is_some() {
                    this.error = failure;
                } else {
                    for person in &mut this.who_spoke.people {
                        person.suggestion = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dismiss_who_spoke(&mut self, cx: &mut Context<Self>) {
        self.who_spoke_dismissed = true;
        cx.notify();
        let key = format!("who_spoke_dismissed:{}", self.session.0);
        // A failed write only means the card is offered again next time.
        let _ = self.runtime.submit(move |services| async move {
            services
                .executor
                .execute(
                    "INSERT INTO app_settings (id, value_json, updated_at) VALUES (?, 'true', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) ON CONFLICT(id) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at".into(),
                    vec![serde_json::json!(key)],
                )
                .await
                .map_err(|error| desktop_runtime::ServiceError::Failed(error.to_string().into()))?;
            Ok(())
        });
    }

    pub(super) fn who_spoke_card(
        &self,
        colors: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.who_spoke_visible() {
            return None;
        }
        // The width of the last frame; the first one has none yet.
        let width = f32::from(self.scroll.handle().bounds().size.width);
        let wide = width == 0. || width >= 640.;
        let people = &self.who_spoke.people;
        let count = match people.len() {
            1 => t("1 person", cx).to_owned(),
            count => tf("{count} people", &[("count", &count.to_string())], cx),
        };
        let names = self.suggested_names();
        let use_names = match names {
            1 => t("Use this name", cx).to_owned(),
            2 => t("Use both names", cx).to_owned(),
            count => tf(
                "Use all {count} names",
                &[("count", &count.to_string())],
                cx,
            ),
        };
        let small = |text: String| {
            div()
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(colors.muted_foreground)
                .child(text)
        };
        let rows: Vec<AnyElement> = people
            .iter()
            .enumerate()
            .map(|(index, person)| self.voice_row(index, person, wide, colors, cx))
            .collect();
        Some(
            div()
                .mb(px(24.))
                // The scroll arrows float over the right edge.
                .mr(px(36.))
                .pt(px(18.))
                .px(px(12.))
                .pb(px(16.))
                .rounded(px(10.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.card)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(12.))
                        .pb(px(10.))
                        .child(
                            div()
                                .font_family(serif_font(cx))
                                .font_weight(SERIF_WEIGHT)
                                .text_size(px(23.))
                                .line_height(px(28.))
                                .child(t("Who spoke when", cx)),
                        )
                        .child(div().flex().items_center().gap(px(10.)).child(small(count)).child(
                            crate::product::controls::info(
                                "who-spoke-info",
                                t("Names come from the calendar invite and from what people said. Nothing changes until you press the button.", cx).into(),
                                &colors,
                            ),
                        )),
                )
                .children(rows)
                .when(wide, |card| {
                    let audio = self.audio.is_some();
                    card.child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .px(px(12.))
                            .pt(px(4.))
                            .child(div().w(px(52.)).flex_shrink_0())
                            .child(div().w(px(142.)).flex_shrink_0())
                            .when(audio, |row| row.child(div().w(px(30.)).flex_shrink_0()))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .justify_between()
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .text_color(colors.muted_foreground)
                                    .children(time_marks(self.who_spoke.total_ms)),
                            )
                            .child(div().w(px(50.)).flex_shrink_0())
                            .child(div().w(px(72.)).flex_shrink_0()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .px(px(12.))
                        .pt(px(18.))
                        .child(
                            button("who-spoke-use-names", colors, use_names, None, true)
                                .when(self.who_spoke_saving, |button| button.opacity(0.5))
                                .on_click(cx.listener(|this, _, _, cx| this.use_suggested_names(cx))),
                        )
                        .child(
                            button("who-spoke-not-now", colors, t("Not now", cx), None, false)
                                .on_click(cx.listener(|this, _, _, cx| this.dismiss_who_spoke(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn play_button(
        &self,
        index: usize,
        name: &str,
        playing: bool,
        start_ms: Option<i64>,
        color: Hsla,
        colors: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id(("who-spoke-play", index))
            .a11y_button(tf(
                if playing {
                    "Pause {name}"
                } else {
                    "Play {name}"
                },
                &[("name", name)],
                cx,
            ))
            .size(px(30.))
            .flex_shrink_0()
            .rounded(radius::ROUND)
            .border_1()
            .border_color(colors.input)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if playing {
                    this.toggle_playback(cx);
                } else if let Some(start_ms) = start_ms {
                    this.seek(start_ms, cx);
                }
            }))
            .child(
                svg()
                    .path(if playing {
                        "meeting/PauseIcon.svg"
                    } else {
                        "meeting/PlayIcon.svg"
                    })
                    .size(px(14.))
                    .text_color(color),
            )
    }

    fn voice_row(
        &self,
        index: usize,
        person: &Person,
        wide: bool,
        colors: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let voice = &person.voice;
        let name = person.name().to_owned();
        let color = voice_color(person.color, &colors);
        let suggested = person.suggestion.is_some();
        let unsure = !voice.named && !suggested;
        let at = self.playing_ms.filter(|&ms| {
            self.audio.is_some()
                && voice
                    .turns
                    .iter()
                    .any(|turn| turn.start_ms <= ms && ms < turn.end_ms)
        });
        let playing = at.is_some() && self.playing;
        let sentence = at.and_then(|ms| {
            person
                .sentences
                .iter()
                .rev()
                .find(|(start_ms, _)| *start_ms <= ms)
                .map(|(_, text)| format!("\u{201c}{text}\u{201d}"))
        });
        let place = if voice.is_you {
            t("Your microphone", cx)
        } else if unsure {
            t("Not sure who this is", cx)
        } else if person.on_invite {
            t("Invited", cx)
        } else {
            t("Not on the invite", cx)
        };
        let letters = if unsure {
            name.trim_start_matches("Speaker ").to_owned()
        } else {
            initials(&name)
        };
        let play = self.audio.is_some().then(|| {
            let start_ms = person.play.map(|turn| turn.start_ms);
            self.play_button(index, &name, playing, start_ms, color, colors, cx)
        });
        let action = if suggested {
            Some((t("Change", cx), "Change {name}"))
        } else if unsure {
            Some((t("Add name", cx), "Add name for {name}"))
        } else {
            None
        }
        .zip(person.segments.first().cloned())
        .map(|((text, label), segment)| {
            div()
                .id(("who-spoke-name", index))
                .a11y_button(tf(label, &[("name", &name)], cx))
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(colors.primary)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.name_voice(segment.clone(), window, cx);
                }))
                .child(text)
        });
        let mut speech = Some(
            div()
                .flex_1()
                .min_w_0()
                .child(wave(
                    voice.turns.clone(),
                    self.who_spoke.total_ms,
                    at,
                    color,
                    colors,
                ))
                .children(sentence.map(|text| {
                    div()
                        .truncate()
                        .pt(px(4.))
                        .text_size(px(12.5))
                        .line_height(px(17.))
                        .child(text)
                })),
        );
        let row = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(avatar(letters, color, colors.card))
            .child(
                div()
                    .w(px(142.))
                    .min_w_0()
                    .map(|column| {
                        if wide {
                            column.flex_shrink_0()
                        } else {
                            column.flex_1()
                        }
                    })
                    .child(
                        div()
                            .truncate()
                            .text_size(px(16.))
                            .line_height(px(21.))
                            .font_weight(MEDIUM)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .text_color(colors.muted_foreground)
                            .child(place),
                    ),
            )
            .children(play)
            .when(wide, |row| row.children(speech.take()))
            .when(wide, |row| {
                row.child(
                    div()
                        .w(px(50.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .font_features(tabular_figures())
                        .text_color(colors.muted_foreground)
                        .child(minutes_label(voice.speaking_ms)),
                )
            })
            .child(
                div()
                    .w(px(72.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .children(action),
            );
        div()
            .py(px(9.))
            .px(px(12.))
            .rounded(px(8.))
            .when(at.is_some(), |row| {
                // In Night the card and the window share one colour.
                row.bg(if is_dark(&colors) {
                    colors.muted
                } else {
                    colors.background
                })
            })
            .child(row)
            // A narrow window has no room beside the name, so the wave takes its own line.
            .children(speech.map(|speech| speech.pt(px(6.))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use takeaway_transcript::{SegmentKey, SegmentWord};

    fn row(id: &str, speaker: i32, human: Option<&str>, label: &str, text: &str) -> Row {
        let start_ms = id.parse::<i64>().unwrap() * 1_000;
        Row {
            id: id.into(),
            key: SegmentKey {
                channel: ChannelProfile::RemoteParty,
                speaker_index: Some(speaker),
                speaker_human_id: human.map(str::to_owned),
            },
            label: label.to_owned().into(),
            start_ms,
            words: vec![SegmentWord {
                text: text.into(),
                start_ms,
                end_ms: start_ms + 900,
                channel: ChannelProfile::RemoteParty,
                is_final: true,
                id: Some(format!("w{id}")),
            }],
            text: text.into(),
        }
    }

    fn human(id: &str, name: &str) -> RenderTranscriptHuman {
        RenderTranscriptHuman {
            human_id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_suggested_voice_shows_the_name_and_a_named_voice_keeps_its_own() {
        let rows = [
            row("0", 0, Some("p1"), "Priya Shah", "Hi, Priya here."),
            row("1", 1, None, "Speaker 1", "Hello, this is Karan."),
            row("2", 2, None, "Speaker 2", "Good morning."),
            row("3", 1, None, "Speaker 1", "Shall we start?"),
        ];
        let invited = [human("p1", "Priya Shah"), human("p2", "Karan Mehta")];
        let who = analyse(&rows, &invited, None, None);
        let names: Vec<&str> = who.people.iter().map(Person::name).collect();
        assert_eq!(names, ["Priya Shah", "Karan Mehta", "Speaker 2"]);
        assert!(who.people[0].suggestion.is_none());
        assert_eq!(who.people[1].suggested_human.as_deref(), Some("p2"));
        assert_eq!(who.people[1].segments, ["1", "3"]);
        assert_eq!(who.people[1].play.unwrap().start_ms, 1_000);
        let colors: Vec<usize> = ["0", "1", "2", "3"].map(|id| who.colors[id]).to_vec();
        assert_eq!(colors, [1, 2, UNSURE, 2]);
    }

    #[test]
    fn play_starts_the_voice_itself_when_someone_else_said_the_name() {
        let rows = [
            row("0", 0, None, "Speaker 1", "Thanks, Karan."),
            row("5", 1, None, "Speaker 2", "Happy to help."),
        ];
        let who = analyse(&rows, &[], None, None);
        assert_eq!(who.people[1].name(), "Karan");
        assert_eq!(who.people[1].play.unwrap().start_ms, 5_000);
    }

    #[test]
    fn a_shared_microphone_is_not_all_you() {
        let mut shared = row("0", 0, None, "Speaker 1", "Hello.");
        shared.key.channel = ChannelProfile::DirectMic;
        assert!(!line(&shared, Some("me")).is_you);
        shared.label = "You".into();
        assert!(line(&shared, Some("me")).is_you);
    }

    #[test]
    fn the_card_shows_only_on_a_finished_unlocked_transcript_with_names_to_offer() {
        assert!(card_visible(false, false, false, false, 1));
        assert!(!card_visible(true, false, false, false, 1));
        assert!(!card_visible(false, true, false, false, 1));
        assert!(!card_visible(false, false, true, false, 1));
        assert!(!card_visible(false, false, false, true, 1));
        assert!(!card_visible(false, false, false, false, 0));
    }

    #[test]
    fn voice_colors_are_readable_as_labels_and_behind_initials() {
        for colors in [Theme::light(), Theme::dark()] {
            for index in 0..VOICE_COLORS.len() {
                let color = voice_color(index, &colors);
                for back in [colors.card, colors.background, colors.muted] {
                    let contrast = crate::ui::theme::tests::contrast(color, back);
                    assert!(contrast >= 4.5, "voice {index} has contrast {contrast}");
                }
            }
        }
    }

    #[gpui::test]
    fn using_the_names_saves_them_and_closes_the_card(cx: &mut gpui::TestAppContext) {
        use super::super::speakers::tests::{settle, sql};

        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = desktop_runtime::RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        for statement in [
            "INSERT INTO sessions (id, title) VALUES ('s', 'Launch plan'), ('later', 'Later')",
            "INSERT INTO humans (id, name) VALUES ('priya', 'Priya Shah')",
            "INSERT INTO session_participants (id, session_id, human_id, source) VALUES ('p1', 's', 'priya', 'manual'), ('p2', 'later', 'priya', 'manual')",
            r#"INSERT INTO transcripts (id, session_id, started_at_ms, ended_at_ms, words_json, speaker_hints_json)
            SELECT 't-' || id, id, 0, 9000,
              '[{"id":"a","text":"Hi, Priya here.","start_ms":100,"end_ms":900,"channel":1},{"id":"b","text":"Karan here.","start_ms":3000,"end_ms":4000,"channel":1}]',
              '[{"id":"a:h","word_id":"a","type":"provider_speaker_index","value":"{\"speaker_index\":0,\"channel\":1}"},{"id":"b:h","word_id":"b","type":"provider_speaker_index","value":"{\"speaker_index\":1,\"channel\":1}"}]'
            FROM sessions WHERE id IN ('s', 'later')"#,
        ] {
            sql(&runtime, statement);
        }

        let store = runtime.clone();
        let (view, window) = cx.add_window_view(|_, cx| {
            TranscriptView::new(store, desktop_runtime::SessionId("s".into()), cx)
        });
        settle(window, &|cx| {
            view.read_with(cx, |view, _| view.who_spoke_visible())
        });
        view.read_with(window, |view, _| {
            let names: Vec<&str> = view.who_spoke.people.iter().map(Person::name).collect();
            assert_eq!(names, ["Priya Shah", "Karan"]);
            assert_eq!(view.items_above_rows(), 1);
            assert!(
                view.segments
                    .iter()
                    .all(|s| s.speaker_label.starts_with("Speaker "))
            );
        });
        view.update(window, |view, cx| view.use_suggested_names(cx));
        settle(window, &|cx| {
            view.read_with(cx, |view, _| {
                let labels: Vec<&str> = view
                    .segments
                    .iter()
                    .map(|s| s.speaker_label.as_str())
                    .collect();
                labels == ["Priya Shah", "Karan"] && !view.who_spoke_visible()
            })
        });

        // "Not now" is remembered for its own meeting the next time the note opens.
        let store = runtime.clone();
        let (view, window) = cx.add_window_view(|_, cx| {
            TranscriptView::new(store, desktop_runtime::SessionId("later".into()), cx)
        });
        settle(window, &|cx| {
            view.read_with(cx, |view, _| view.who_spoke_visible())
        });
        view.update(window, |view, cx| view.dismiss_who_spoke(cx));
        let (again, window) = cx.add_window_view(|_, cx| {
            TranscriptView::new(runtime, desktop_runtime::SessionId("later".into()), cx)
        });
        settle(window, &|cx| {
            again.read_with(cx, |view, _| {
                view.who_spoke_dismissed && !view.segments.is_empty()
            })
        });
        again.read_with(window, |view, _| assert!(!view.who_spoke_visible()));
    }
}
