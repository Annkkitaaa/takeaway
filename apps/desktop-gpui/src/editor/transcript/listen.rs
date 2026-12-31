//! Playing the recording from the transcript.

use std::path::PathBuf;
use std::time::Duration;

use gpui::Context;

use super::TranscriptView;
use crate::meeting::{
    MeetingServices,
    playback::{Command, State},
};

impl TranscriptView {
    /// The session's saved audio: it decides the empty screen's copy, makes words seekable
    /// and follows playback for the current line.
    pub fn set_audio(&mut self, audio: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.audio == audio {
            return;
        }
        self.audio = audio;
        self.playing_ms = None;
        self.playing = false;
        self._playback = self.audio.clone().and_then(|path| {
            let playback = cx.try_global::<MeetingServices>()?.playback.clone();
            Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let snapshot = playback.snapshot();
                    let ms = (snapshot.path.as_ref() == Some(&path))
                        .then_some(snapshot.position.as_millis() as i64)
                        .filter(|ms| *ms > 0);
                    let playing = ms.is_some() && matches!(snapshot.state(), State::Playing);
                    if this
                        .update(cx, |this, cx| {
                            if this.playing_ms != ms || this.playing != playing {
                                this.playing_ms = ms;
                                this.playing = playing;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }))
        });
        self.apply_pending_reveal(cx);
        cx.notify();
    }

    /// Seeks and plays for a clicked word.
    pub(super) fn seek(&mut self, start_ms: i64, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.sought_ms.push(start_ms);
        let (Some(audio), Some(services)) = (&self.audio, cx.try_global::<MeetingServices>())
        else {
            return;
        };
        let playback = services.playback.clone();
        // The player is shared: another window's note may have its own recording loaded.
        if playback.snapshot().path.as_ref() != Some(audio) {
            let _ = playback.send(Command::Open(audio.clone()));
        }
        let _ = playback.send(Command::Seek(Duration::from_millis(start_ms.max(0) as u64)));
        let _ = playback.send(Command::Play);
    }

    /// Pause while playing, otherwise play this note's recording.
    pub(super) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let (Some(audio), Some(services)) =
            (self.audio.clone(), cx.try_global::<MeetingServices>())
        else {
            return;
        };
        if self.live(cx).is_some() {
            return;
        }
        let playback = services.playback.clone();
        let snapshot = playback.snapshot();
        if snapshot.path.as_ref() != Some(&audio) {
            let _ = playback.send(Command::Open(audio));
            let _ = playback.send(Command::Play);
            return;
        }
        let _ = playback.send(match snapshot.state() {
            State::Playing => Command::Pause,
            State::Paused | State::Stopped => Command::Play,
        });
    }
}
