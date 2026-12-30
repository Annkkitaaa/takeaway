//! A hosted provider hears a stereo capture (mic left, system audio right)
//! downmixed, so its words say nothing about who spoke. This puts each word
//! back on the side that was clearly louder while it was spoken: channel 0
//! (the user's mic) or channel 1 (the far end of a call), so labels and the
//! bleed pass work as they do for channel-split captures.

use speech_interface::batch::{Response, Word};
use takeaway_audio_utils::Source;

use super::BatchParams;
use super::bleed::apply_suppression;
use super::diarize::is_local_batch;
use crate::batch::TARGET_SAMPLE_RATE;

const FRAMES_PER_SECOND: usize = 100;
const FRAME_SAMPLES: usize = TARGET_SAMPLE_RATE as usize / FRAMES_PER_SECOND;
/// Double-talk, or speaker echo with echo cancellation off, puts one voice on
/// both sides. A word moves to the system side when it is this much louder there,
/// or when the mic is no more than this above the echo to expect.
const MARGIN_DB: f64 = 6.0;
/// A side quieter than this is silent. A silent mic never wins a word the call is heard on, and
/// a silent call takes no word from the mic.
const SILENT_DB: f64 = -60.0;
/// The user's own voice; echo left after cancellation mostly stays under it.
const SPEECH_DB: f64 = -45.0;
/// Echo is judged only after the other side has talked for this many frames (5 s).
const ECHO_FRAMES: usize = 5 * FRAMES_PER_SECOND;
/// The mic with and without the other side is compared inside stretches this long, so a room
/// that grows louder during a recording is not heard as echo.
const ECHO_BLOCK_FRAMES: usize = 30 * FRAMES_PER_SECOND;
/// The longest pause between two words of one sentence.
const SENTENCE_GAP_SECS: f64 = 1.0;
/// A word this close behind the one before it was said in the same breath.
const TRAILING_GAP_SECS: f64 = 0.3;
/// The noise of a quiet room. Speech, however soft, has a tenth of a second louder than this.
const ROOM_NOISE_DB: f64 = -55.0;
/// A recording made at a low level is judged by its own speech: noise is this far below it.
const NOISE_BELOW_SPEECH_DB: f64 = 15.0;
const LOUDNESS_FRAMES: usize = FRAMES_PER_SECOND / 10;
/// A provider's word times can be this far off.
const WORD_SLACK_SECS: f64 = 0.25;
const MIC_CHANNEL: i32 = 0;
const SYSTEM_CHANNEL: i32 = 1;

pub(super) async fn attribute_mixed_channels(
    params: &BatchParams,
    listen_params: &speech_interface::ListenParams,
    response: &mut Response,
) {
    if listen_params.channels != 2 || is_local_batch(params) {
        return;
    }
    let [channel] = response.results.channels.as_slice() else {
        return;
    };
    // Providers that already say which side a word came from keep their answer.
    if channel
        .alternatives
        .iter()
        .flat_map(|alternative| &alternative.words)
        .any(|word| word.channel == SYSTEM_CHANNEL)
    {
        return;
    }
    let path = params.file_path.clone();
    let energy = match tokio::task::spawn_blocking(move || side_energy(&path)).await {
        Ok(Ok(energy)) => energy,
        Ok(Err(_)) | Err(_) => {
            tracing::warn!(
                error.type = "channel_attribution_failed",
                "channel_attribution_failed"
            );
            return;
        }
    };
    let several_participants = listen_params.num_speakers.is_some_and(|count| count >= 2)
        || listen_params.min_speakers.is_some_and(|count| count >= 2);
    drop_unspoken_words(response, &energy);
    attribute_words(response, &energy, several_participants);
}

/// Providers can write whole sentences into a silent stretch, in any language. A word is kept
/// unless neither side made a sound near it.
fn drop_unspoken_words(response: &mut Response, energy: &[Vec<f64>; 2]) {
    let loudness: Vec<f64> = energy[0]
        .chunks(LOUDNESS_FRAMES)
        .zip(energy[1].chunks(LOUDNESS_FRAMES))
        .map(|(mic, system)| {
            let power =
                |side: &[f64]| side.iter().sum::<f64>() / (side.len() * FRAME_SAMPLES) as f64;
            power(mic).max(power(system))
        })
        .collect();
    // The level the recording holds for a second in all, so a click doesn't count as speech.
    let mut loudest = loudness.clone();
    loudest.sort_by(|a, b| b.total_cmp(a));
    let Some(speech) = loudest.get(FRAMES_PER_SECOND / LOUDNESS_FRAMES - 1) else {
        return;
    };
    let power = |db: f64| 10f64.powf(db / 10.0);
    let noise = power(ROOM_NOISE_DB).min(speech * power(-NOISE_BELOW_SPEECH_DB));
    let blocks_per_second = (FRAMES_PER_SECOND / LOUDNESS_FRAMES) as f64;
    for channel in &mut response.results.channels {
        for alternative in &mut channel.alternatives {
            let unspoken: Vec<bool> = alternative
                .words
                .iter()
                .map(|word| {
                    let from =
                        ((word.start - WORD_SLACK_SECS).max(0.0) * blocks_per_second) as usize;
                    let to = ((word.end + WORD_SLACK_SECS) * blocks_per_second).ceil() as usize;
                    // A word past the end of the audio has nothing to be judged by.
                    loudness
                        .get(from..to.min(loudness.len()))
                        .is_some_and(|near| !near.is_empty() && near.iter().all(|&it| it < noise))
                })
                .collect();
            let count = unspoken.iter().filter(|&&it| it).count();
            if count > 0 {
                tracing::info!(words = count, "batch_unspoken_words_dropped");
            }
            apply_suppression(alternative, &unspoken);
        }
    }
}

/// Energy per 10 ms frame of the mic and system sides of a stereo recording.
fn side_energy(path: &str) -> Result<[Vec<f64>; 2], String> {
    let source = takeaway_audio_utils::source_from_path(path).map_err(|e| e.to_string())?;
    if u16::from(source.channels()) != 2 {
        return Err("not a two-channel recording".to_string());
    }
    let mut energy = [Vec::new(), Vec::new()];
    let mut filled = 0usize;
    takeaway_audio_utils::for_each_resampled_channel_block::<_, takeaway_audio_utils::Error>(
        source,
        TARGET_SAMPLE_RATE,
        |channels| {
            for (mic, system) in channels[0].iter().zip(channels[1]) {
                if filled == 0 {
                    energy[0].push(0.0);
                    energy[1].push(0.0);
                }
                *energy[0].last_mut().unwrap() += f64::from(mic * mic);
                *energy[1].last_mut().unwrap() += f64::from(system * system);
                filled = (filled + 1) % FRAME_SAMPLES;
            }
            Ok(())
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(energy)
}

/// Whether the other side comes back on the mic: while it talks the mic is clearly louder than
/// while it doesn't, in most stretches that have both. Headphones, a fan or a hum leave the
/// two alike.
// shortcut: under 5 s of the other side talking counts as no echo.
fn echo_on_mic(energy: &[Vec<f64>; 2]) -> bool {
    let power = |db: f64| FRAME_SAMPLES as f64 * 10f64.powf(db / 10.0);
    let low = |frames: &mut Vec<f64>| {
        let at = frames.len() / 5;
        *frames.select_nth_unstable_by(at, f64::total_cmp).1
    };
    let (mut heard, mut rises) = (0, Vec::new());
    for (mics, systems) in energy[0]
        .chunks(ECHO_BLOCK_FRAMES)
        .zip(energy[1].chunks(ECHO_BLOCK_FRAMES))
    {
        let (mut talking, mut quiet) = (Vec::new(), Vec::new());
        for (mic, system) in mics.iter().zip(systems) {
            if *system >= power(SPEECH_DB) {
                talking.push(*mic);
            } else {
                quiet.push(*mic);
            }
        }
        heard += talking.len();
        if talking.len() >= FRAMES_PER_SECOND && quiet.len() >= FRAMES_PER_SECOND {
            rises.push(low(&mut talking) / low(&mut quiet).max(power(SILENT_DB)));
        }
    }
    if heard < ECHO_FRAMES || rises.is_empty() {
        return false;
    }
    // The lower middle one: a missed echo only loses the fix.
    let middle = (rises.len() - 1) / 2;
    *rises.select_nth_unstable_by(middle, f64::total_cmp).1 >= 10f64.powf(MARGIN_DB / 10.0)
}

/// How much louder than the call's own sound its echo is on the mic, in dB: a low value (the
/// 20th percentile) while the other side talks, so the user's own talking barely raises it.
/// `None` until there is enough of that to tell, or when it says the mic is the louder one:
/// that is not known to be echo, and no word moves unsure.
// shortcut: echo louder on the mic than in the call's own sound stays with the user.
fn echo_gain(energy: &[Vec<f64>; 2]) -> Option<f64> {
    let speech = FRAME_SAMPLES as f64 * 10f64.powf(SPEECH_DB / 10.0);
    let mut gains: Vec<f64> = energy[0]
        .iter()
        .zip(&energy[1])
        .filter(|(_, system)| **system >= speech)
        .map(|(mic, system)| 10.0 * ((mic + 1e-12) / system).log10())
        .collect();
    if gains.len() < ECHO_FRAMES {
        return None;
    }
    let low = gains.len() / 5;
    let gain = *gains.select_nth_unstable_by(low, f64::total_cmp).1;
    (gain <= 0.0).then_some(gain)
}

fn attribute_words(
    response: &mut Response,
    energy: &[Vec<f64>; 2],
    several_participants: bool,
) -> bool {
    let window = |values: &[f64], start: f64, end: f64| {
        let from = ((start.max(0.0) * FRAMES_PER_SECOND as f64) as usize).min(values.len());
        let to = ((end.max(start) * FRAMES_PER_SECOND as f64).ceil() as usize)
            .max(from + 1)
            .min(values.len());
        let frames = &values[from..to];
        frames.iter().sum::<f64>() / (frames.len().max(1) * FRAME_SAMPLES) as f64
    };
    let db = |power: f64| 10.0 * (power + 1e-12).log10();
    let echo_gain = echo_gain(energy);
    let echoing = echo_on_mic(energy);
    let words = response
        .results
        .channels
        .iter_mut()
        .flat_map(|channel| channel.alternatives.iter_mut())
        .flat_map(|alternative| alternative.words.iter_mut());
    let mut sides: Vec<_> = words
        .map(|word| {
            let mic = db(window(&energy[0], word.start, word.end));
            let system = db(window(&energy[1], word.start, word.end));
            // Speakers: a mic no louder than the echo to expect holds only the other side.
            let echo = system >= SPEECH_DB
                && echo_gain.is_some_and(|gain| mic - system < gain + MARGIN_DB);
            let louder_system = echo || system - mic >= MARGIN_DB;
            let clearly_mic = !echo && mic >= SPEECH_DB && mic - system >= MARGIN_DB;
            // With no echo on the mic a word goes where the call is clearly louder, and nothing
            // else moves it: no silent-mic rule and no joining of sentences.
            if !echoing {
                return (word, system - mic >= MARGIN_DB, false, true, false, false);
            }
            let call_sounds = system >= SILENT_DB;
            (
                word,
                louder_system,
                mic < SILENT_DB && call_sounds,
                clearly_mic,
                mic >= SPEECH_DB,
                call_sounds,
            )
        })
        .collect();
    // A silent system side with several people expected is a room sharing the
    // mic; the provider's own speaker split is the better answer there.
    let a_call = sides.iter().any(|side| side.1);
    if several_participants && !a_call {
        return false;
    }
    if a_call {
        for side in &mut sides {
            side.1 |= side.2;
        }
        // A word the mic does not clearly own stays in the other side's sentence
        // beside it: forwards for sentence ends, backwards for sentence starts.
        for i in 1..sides.len() {
            join_sentence(&mut sides, i, i - 1);
        }
        for i in (1..sides.len()).rev() {
            join_sentence(&mut sides, i - 1, i);
        }
        for i in 1..sides.len() {
            keep_trailing_word(&mut sides, i);
        }
    }
    for (word, louder_system, ..) in sides {
        word.channel = if louder_system {
            SYSTEM_CHANNEL
        } else {
            MIC_CHANNEL
        };
    }
    true
}

/// `(word, on the system side, silent mic under a louder call, clearly the mic, the mic is
/// speaking, the call makes sound)`
type Side<'a> = (&'a mut Word, bool, bool, bool, bool, bool);

fn join_sentence(sides: &mut [Side<'_>], word: usize, neighbour: usize) {
    let (this, other) = (&sides[word], &sides[neighbour]);
    let gap = (this.0.start - other.0.end).max(other.0.start - this.0.end);
    // Echo can be louder on the mic than the call's own sound, so sound at all is enough here.
    if this.5 && !this.3 && other.1 && this.0.speaker == other.0.speaker && gap <= SENTENCE_GAP_SECS
    {
        sides[word].1 = true;
    }
}

/// The other side starting up over the user's last word is louder for that word alone, and the
/// word is still the end of the user's sentence. One the provider gave another voice, one after a
/// finished sentence, and one that carries on into the other side's words all stay over there.
fn keep_trailing_word(sides: &mut [Side<'_>], word: usize) {
    let (before, this) = (&sides[word - 1], &sides[word]);
    let speaker = this.0.speaker;
    let carries_on = sides.get(word + 1).is_some_and(|next| {
        next.1 && next.0.speaker == speaker && next.0.start - this.0.end <= SENTENCE_GAP_SECS
    });
    let finished = before
        .0
        .punctuated_word
        .as_deref()
        .is_some_and(|text| text.ends_with(['.', '?', '!', '।', '—']));
    if this.1
        && this.4
        && !before.1
        && before.3
        && before.0.speaker == speaker
        && this.0.start - before.0.end <= TRAILING_GAP_SECS
        && !finished
        && !carries_on
    {
        sides[word].1 = false;
    }
}

#[cfg(test)]
mod tests {
    use speech_interface::batch::{Alternatives, Channel, Response, Results, Word};

    use super::*;

    fn word(text: &str, start: f64, end: f64) -> Word {
        Word {
            word: text.to_string(),
            start,
            end,
            confidence: 1.0,
            channel: 2,
            speaker: Some(0),
            punctuated_word: Some(text.to_string()),
        }
    }

    fn response(words: Vec<Word>) -> Response {
        Response {
            metadata: serde_json::json!({}),
            results: Results {
                channels: vec![Channel {
                    alternatives: vec![Alternatives {
                        transcript: String::new(),
                        confidence: 1.0,
                        words,
                    }],
                }],
            },
        }
    }

    /// One second each of: speech on the mic only, on the system side only,
    /// then on both at the same level.
    fn stereo_fixture() -> tempfile::NamedTempFile {
        let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: TARGET_SAMPLE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(file.path(), spec).unwrap();
        let rate = TARGET_SAMPLE_RATE as usize;
        for i in 0..rate * 3 {
            let tone = 0.3 * (i as f32 * 0.07).sin();
            let (mic, system) = match i / rate {
                0 => (tone, 0.0),
                1 => (0.0, tone),
                _ => (tone, tone),
            };
            writer.write_sample(mic).unwrap();
            writer.write_sample(system).unwrap();
        }
        writer.finalize().unwrap();
        file
    }

    fn channels(response: &Response) -> Vec<i32> {
        response.results.channels[0].alternatives[0]
            .words
            .iter()
            .map(|word| word.channel)
            .collect()
    }

    #[test]
    fn hosted_mixed_words_are_attributed_to_the_louder_channel() {
        let fixture = stereo_fixture();
        let energy = side_energy(fixture.path().to_str().unwrap()).unwrap();
        let mut hosted = response(vec![
            word("mine", 0.1, 0.9),
            word("theirs", 1.1, 1.9),
            Word {
                speaker: Some(1),
                ..word("both", 2.1, 2.9)
            },
        ]);

        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [0, 1, 0]);
    }

    #[test]
    fn shared_room_mic_keeps_the_provider_channels() {
        let fixture = stereo_fixture();
        let energy = side_energy(fixture.path().to_str().unwrap()).unwrap();
        let mut room = response(vec![word("hello", 0.1, 0.5), word("there", 0.5, 0.9)]);

        assert!(!attribute_words(&mut room, &energy, true));
        assert_eq!(channels(&room), [2, 2]);
        // A solo memo has nobody else to be: its words are the user's.
        assert!(attribute_words(&mut room, &energy, false));
        assert_eq!(channels(&room), [0, 0]);
    }

    #[test]
    fn mixed_hosted_echo_copy_is_suppressed_after_channel_attribution() {
        // The guest speaks on the system side from 1.0 s; the speaker echo of
        // it reaches the mic from 1.4 s and the provider transcribes both.
        let mut energy = [vec![0.0; 200], vec![0.0; 200]];
        energy[1][100..140].fill(1.0);
        energy[0][140..180].fill(1.0);
        let mut hosted = response(
            ["Sorry", "for", "the", "delay"]
                .iter()
                .cycle()
                .take(8)
                .enumerate()
                .map(|(i, text)| word(text, 1.0 + i as f64 * 0.1, 1.1 + i as f64 * 0.1))
                .collect(),
        );

        assert!(attribute_words(&mut hosted, &energy, true));
        super::super::bleed::suppress_cross_channel_bleed(&mut hosted);
        let kept: Vec<_> = hosted.results.channels[0].alternatives[0]
            .words
            .iter()
            .map(|word| (word.word.as_str(), word.channel))
            .collect();
        assert_eq!(kept, [("Sorry", 1), ("for", 1), ("the", 1), ("delay", 1)]);
    }

    /// Frame energy of a level in dBFS.
    fn level(db: f64) -> f64 {
        10f64.powf(db / 10.0) * FRAME_SAMPLES as f64
    }

    /// The guest talks from 1 s to 3 s; `mic` sets levels for spans of seconds.
    fn call(mic: &[(f64, f64, f64)]) -> [Vec<f64>; 2] {
        let mut energy = [vec![0.0; 500], vec![0.0; 500]];
        energy[1][100..300].fill(level(-28.0));
        for &(from, to, db) in mic {
            energy[0][(from * 100.0) as usize..(to * 100.0) as usize].fill(level(db));
        }
        energy
    }

    /// Adds 12 s in which the other side talks and `echo` dB of it is on the mic: a speaker call.
    fn on_speakers(mut energy: [Vec<f64>; 2], echo: f64) -> [Vec<f64>; 2] {
        energy[0].extend([level(echo); 1200]);
        energy[1].extend([level(-28.0); 1200]);
        energy
    }

    fn texts(response: &Response) -> Vec<&str> {
        response.results.channels[0].alternatives[0]
            .words
            .iter()
            .map(|word| word.word.as_str())
            .collect()
    }

    /// Ten seconds of a quiet room, then five of speech at `speech` dB on the mic.
    fn silent_start(room: f64, speech: f64) -> [Vec<f64>; 2] {
        let mut mic = vec![level(room); 1000];
        mic.extend([level(speech); 500]);
        [mic, vec![0.0; 1500]]
    }

    #[test]
    fn words_nobody_said_in_a_silent_start_are_dropped() {
        for room in [-60.0, -62.0, -67.0] {
            let mut hosted = response(vec![
                word("made", 2.0, 2.4),
                word("up", 6.0, 6.3),
                word("Real", 10.1, 10.4),
                word("words", 10.5, 10.9),
            ]);
            drop_unspoken_words(&mut hosted, &silent_start(room, -31.0));
            assert_eq!(texts(&hosted), ["Real", "words"], "{room} dB");
            assert_eq!(
                hosted.results.channels[0].alternatives[0].transcript,
                "Real words"
            );
        }
    }

    #[test]
    fn soft_speech_and_quiet_recordings_keep_their_words() {
        // Someone far from the mic, under a loud speaker.
        let mut soft = response(vec![word("softly", 2.0, 2.4), word("loud", 11.0, 11.4)]);
        drop_unspoken_words(&mut soft, &silent_start(-50.0, -25.0));
        assert_eq!(texts(&soft), ["softly", "loud"]);
        // A whole recording made at a very low level.
        let mut low = response(vec![word("low", 2.0, 2.4), word("level", 11.0, 11.4)]);
        drop_unspoken_words(&mut low, &silent_start(-62.0, -58.0));
        assert_eq!(texts(&low), ["low", "level"]);
        // Only the other side of the call speaks.
        let mut other = response(vec![word("theirs", 1.5, 1.9)]);
        drop_unspoken_words(&mut other, &call(&[]));
        assert_eq!(texts(&other), ["theirs"]);
    }

    fn said(text: &str, start: f64, speaker: usize) -> Word {
        Word {
            speaker: Some(speaker),
            ..word(text, start, start + 0.3)
        }
    }

    #[test]
    fn echo_in_the_other_sides_sentence_stays_with_it() {
        // Echo as loud as the system side on the first, a middle and the last word,
        // then a word where both sides are silent, which stays where it was said.
        let energy = call(&[(1.0, 1.3, -30.0), (1.8, 2.1, -30.0), (2.6, 2.9, -30.0)]);
        let energy = on_speakers(energy, -30.0);
        let mut hosted = response(vec![
            said("The", 1.0, 0),
            said("notes", 1.4, 0),
            said("are", 1.8, 0),
            said("all", 2.2, 0),
            said("done", 2.6, 0),
            said("about", 4.0, 0),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 1, 1, 1, 1, 0]);
    }

    #[test]
    fn a_far_sentence_is_not_cut_by_its_echo_on_the_mic() {
        // Two words inside one sentence, and then the last word of a Hindi one.
        let shapes: [(&[&str], (f64, f64)); 2] = [
            (&["Pack", "the", "van.", "Red", "boxes."], (1.8, 2.5)),
            (&["अच्छा,", "चाय", "ठंडी", "हो", "गई।"], (2.6, 2.9)),
        ];
        for (sentence, (from, to)) in shapes {
            let energy = on_speakers(call(&[(from, to, -29.0)]), -30.0);
            let mut hosted = response(
                sentence
                    .iter()
                    .enumerate()
                    .map(|(i, text)| said(text, 1.0 + i as f64 * 0.4, 0))
                    .collect(),
            );
            assert!(attribute_words(&mut hosted, &energy, true));
            assert_eq!(channels(&hosted), [SYSTEM_CHANNEL; 5]);
        }
    }

    #[test]
    fn echo_louder_on_the_mic_than_in_the_call_does_not_cut_a_sentence() {
        let energy = on_speakers(call(&[(1.8, 2.1, -25.0)]), -25.0);
        let mut hosted = response(vec![
            said("The", 1.0, 0),
            said("notes", 1.4, 0),
            said("are", 1.8, 0),
            said("done", 2.2, 0),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [SYSTEM_CHANNEL; 4]);
    }

    #[test]
    fn a_quiet_sentence_end_over_a_silent_call_stays_the_users() {
        // The guest stops at 3 s. The user's sentence trails off under -60 dB, and another
        // trails off above it right after a word the provider gave the same number.
        let energy = on_speakers(call(&[(3.5, 3.8, -30.0), (3.9, 4.2, -65.0)]), -30.0);
        let mut hosted = response(vec![
            said("Right.", 2.6, 0),
            said("about", 3.5, 1),
            said("it.", 3.9, 1),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 0, 0]);

        let energy = on_speakers(call(&[(3.3, 3.6, -52.0)]), -30.0);
        let mut one_number = response(vec![said("Right.", 2.6, 0), said("so.", 3.3, 0)]);
        assert!(attribute_words(&mut one_number, &energy, true));
        assert_eq!(channels(&one_number), [1, 0]);
    }

    #[test]
    fn a_word_timed_past_the_end_of_the_sound_stays_the_users() {
        let energy = on_speakers(call(&[]), -30.0);
        let mut hosted = response(vec![said("The", 1.0, 0), said("bye", 60.0, 1)]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 0]);
    }

    #[test]
    fn without_echo_a_word_moves_only_when_the_call_is_clearly_louder() {
        // Headphones: the guest talks for 8 s over a steady hum, and none of it is on the mic.
        let mut energy = [vec![0.0; 1500], vec![level(-58.0); 1500]];
        energy[1][100..900].fill(level(-28.0));
        for (from, db) in [(950, -30.0), (990, -62.0), (330, -52.0)] {
            energy[0][from..from + 30].fill(level(db));
        }
        let mut hosted = response(vec![
            said("The", 3.0, 0),
            said("so.", 3.3, 0),
            said("about", 9.5, 1),
            said("it.", 9.9, 1),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        // 1.0.4's rule, word for word: the other side only where it is 6 dB over the mic.
        assert_eq!(channels(&hosted), [1, 1, 0, 0]);
    }

    #[test]
    fn a_room_that_grows_louder_as_the_call_starts_is_not_echo() {
        // Headphones. Five quiet minutes, then the call, and a fan reaches the mic.
        let mut energy = [vec![level(-62.0); 30_000], vec![0.0; 30_000]];
        energy[0].extend(vec![level(-50.0); 6000]);
        energy[1].extend(vec![level(-55.0); 6000]);
        for from in (30_000..36_000).step_by(1000) {
            energy[1][from..from + 300].fill(level(-25.0));
        }
        energy[0][30_330..30_360].fill(level(-47.0));
        let mut hosted = response(vec![said("Right.", 302.6, 0), said("so.", 303.3, 0)]);
        assert!(attribute_words(&mut hosted, &energy, true));
        // The guest's word, then the user's soft one, as 1.0.4 has it.
        assert_eq!(channels(&hosted), [1, 0]);
    }

    #[test]
    fn the_users_own_yes_and_okay_stay_theirs() {
        // Speakers: "yes" over the guest, another voice. Headphones: "okay" in a pause.
        let energy = on_speakers(call(&[(1.8, 2.1, -20.0), (3.5, 3.8, -50.0)]), -30.0);
        let mut hosted = response(vec![
            said("The", 1.0, 0),
            said("yes", 1.8, 1),
            said("notes", 2.2, 0),
            said("okay", 3.5, 1),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 0, 1, 0]);
    }

    #[test]
    fn speaker_echo_closer_than_the_margin_is_still_the_other_side() {
        // The call talks for 10 s and its echo reaches the mic only 2 dB under it. The user
        // talks well over the echo at 5 s, and alone at 12 s.
        let mut energy = [vec![0.0; 1500], vec![0.0; 1500]];
        energy[1][0..1000].fill(level(-28.0));
        energy[0][0..1000].fill(level(-30.0));
        energy[0][500..530].fill(level(-18.0));
        energy[0][1200..1230].fill(level(-30.0));
        let mut hosted = response(vec![
            said("budget", 2.0, 0),
            said("wait", 5.0, 1),
            said("sorry", 12.0, 1),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 0, 0]);
    }

    #[test]
    fn a_far_hum_under_a_talking_user_takes_none_of_their_words() {
        // Headphones: the call sends only a hum, and the user talks for more than half of it,
        // then for nearly all of it.
        for talking in [900, 1400] {
            let mut energy = [vec![level(-70.0); 1500], vec![level(-40.0); 1500]];
            energy[0][0..talking].fill(level(-25.0));
            let mut hosted = response(vec![said("budget", 2.0, 0)]);
            attribute_words(&mut hosted, &energy, false);
            assert_eq!(channels(&hosted), [0], "talking for {talking} frames");
        }
    }

    #[test]
    fn a_silent_mic_on_a_speaker_call_gives_it_no_word() {
        // A far side too faint to be 6 dB over the mic's noise floor.
        let mut energy = call(&[(4.0, 4.5, -62.0)]);
        energy[1][400..450].fill(level(-58.0));
        let mut hosted = response(vec![said("The", 1.0, 0), said("bye", 4.1, 1)]);
        let energy = on_speakers(energy, -30.0);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 1]);
    }

    #[test]
    fn both_talking_at_once_keeps_each_voice() {
        // The user talks over the guest at about the same level.
        let energy = call(&[(1.5, 2.2, -28.0)]);
        let mut hosted = response(vec![
            said("The", 1.0, 0),
            said("wait", 1.5, 1),
            said("sorry", 1.9, 1),
            said("notes", 2.3, 0),
        ]);
        assert!(attribute_words(&mut hosted, &energy, true));
        assert_eq!(channels(&hosted), [1, 0, 0, 1]);
    }

    #[test]
    fn a_recording_with_no_call_sound_loses_no_word() {
        let mut energy = call(&[(1.0, 1.3, -30.0), (2.0, 2.3, -50.0)]);
        energy[1].fill(0.0);
        let words = || {
            response(vec![
                said("one", 1.0, 0),
                said("two", 2.0, 1),
                said("three", 4.0, 0),
            ])
        };
        // A solo memo: every word is the user's.
        let mut memo = words();
        assert!(attribute_words(&mut memo, &energy, false));
        super::super::bleed::suppress_cross_channel_bleed(&mut memo);
        assert_eq!(channels(&memo), [0, 0, 0]);
        // A room sharing the mic keeps the provider's speaker split.
        let mut room = words();
        assert!(!attribute_words(&mut room, &energy, true));
        super::super::bleed::suppress_cross_channel_bleed(&mut room);
        assert_eq!(channels(&room), [2, 2, 2]);
    }

    /// The user says "Just as we planned"; on "planned" the other side starts up, louder.
    fn talked_over_at_the_end() -> [Vec<f64>; 2] {
        let mut energy = [vec![level(-90.0); 300], vec![level(-90.0); 300]];
        energy[0][..100].fill(level(-30.0));
        energy[0][100..130].fill(level(-32.0));
        energy[1][100..230].fill(level(-22.0));
        energy
    }

    #[test]
    fn a_sentence_the_user_began_keeps_its_last_word() {
        let mut heard = response(vec![
            word("Just", 0.0, 0.3),
            word("as", 0.3, 0.6),
            word("we", 0.6, 1.0),
            word("planned", 1.0, 1.3),
        ]);
        assert!(attribute_words(
            &mut heard,
            &on_speakers(talked_over_at_the_end(), -30.0),
            false
        ));
        assert_eq!(channels(&heard), [MIC_CHANNEL; 4]);
    }

    #[test]
    fn a_real_interruption_still_goes_to_the_other_side() {
        let heard = |next: Word| {
            let mut heard = response(vec![word("we", 0.6, 1.0), next, word("door", 1.3, 1.6)]);
            assert!(attribute_words(
                &mut heard,
                &on_speakers(talked_over_at_the_end(), -30.0),
                false
            ));
            channels(&heard)
        };
        // Another voice.
        assert_eq!(heard(said("wait", 1.0, 1))[1], SYSTEM_CHANNEL);
        // The start of what the other side goes on to say.
        assert_eq!(heard(word("so", 1.0, 1.3))[1..], [SYSTEM_CHANNEL; 2]);
    }
}
