//! A short tune for each moment of a recording, and the one-time note that says how to turn
//! them off.

use desktop_runtime::{RuntimeHandle, SessionId};
use gpui::Context;
use serde_json::json;

use super::{ApplicationView, release_notes, toasts};
use crate::{
    meeting::{automation, capture::Phase},
    platform::sounds::{ENDED, NEEDS_YOU, STARTED},
    product::local::webhooks,
    workspace::{SummaryEvent, navigation::Route},
};

const TIP_SHOWN_KEY: &str = "gpui_sounds_tip_shown";

#[derive(Default)]
pub(super) struct Tunes {
    recording: bool,
    /// The recording that just ended, until its notes are written or turn out not to be coming.
    waiting: Option<SessionId>,
}

impl Tunes {
    /// The tune this tick calls for. `held` is a start past its checks, just before the
    /// microphone opens: one that never got that far makes no sound.
    fn step(&mut self, phase: Phase, held: bool) -> Option<&'static str> {
        let recording = match phase {
            Phase::Loading if !held => return None,
            Phase::Loading | Phase::Listening => true,
            Phase::Finalizing | Phase::Idle | Phase::Failed => false,
        };
        if self.recording == recording {
            return None;
        }
        self.recording = recording;
        match phase {
            // Said once by `recording_failed`, which also covers a start that never recorded.
            Phase::Failed => None,
            _ if recording => Some(STARTED),
            _ => Some(ENDED),
        }
    }
}

impl ApplicationView {
    pub(super) fn follow_tunes(&mut self, phase: Phase, cx: &mut Context<Self>) {
        let held = self
            .services
            .as_ref()
            .is_some_and(|services| services.capture.active_capture().is_some());
        let Some(tune) = self.tunes.step(phase, held) else {
            return;
        };
        if automation::play_tune(tune, cx) && tune == STARTED {
            show_tip_once(self.runtime.clone(), cx);
        }
    }

    pub(super) fn recording_failed(&mut self, cx: &mut Context<Self>) {
        automation::play_tune(NEEDS_YOU, cx);
    }

    pub(super) fn awaiting_notes(&mut self, session: SessionId) {
        self.tunes.waiting = Some(session);
    }

    pub(super) fn summary_event(&mut self, event: &SummaryEvent, cx: &mut Context<Self>) {
        match event {
            SummaryEvent::Completed { session, title, .. } => {
                self.summary_completed(session.clone(), title, cx)
            }
            SummaryEvent::AutoFinished { session, status } => {
                let waited = self.tunes.waiting.take_if(|waiting| *waiting == *session);
                // Without notes to come, the saved transcript is what's ready.
                if waited.is_some() && *status == "skipped_no_model" {
                    automation::transcript_ready(cx);
                }
            }
            SummaryEvent::Started(_) | SummaryEvent::AutoStarted(_) => {}
        }
    }

    pub(super) fn summary_completed(
        &mut self,
        session: SessionId,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        automation::summary_ready(&session, title, cx);
        webhooks::dispatch(&self.runtime, webhooks::Trigger::NoteEnhanced, session);
    }
}

/// On the first recording with sounds on. It stays until dismissed: the person is on a call.
fn show_tip_once(runtime: RuntimeHandle, cx: &mut Context<ApplicationView>) {
    cx.spawn(async move |this, cx| {
        match release_notes::record(&runtime, TIP_SHOWN_KEY, json!(true)).await {
            Ok(None) => {
                let _ = this.update(cx, |_, cx| show_tip(cx));
            }
            Ok(Some(_)) => {}
            Err(error) => tracing::warn!(%error, "the sounds tip was not recorded"),
        }
    })
    .detach();
}

fn show_tip(cx: &mut Context<ApplicationView>) {
    let this = cx.entity().downgrade();
    let toast = toasts::Toast::info(crate::i18n::t("That sound means you're recording", cx))
        .id("sounds-tip")
        .description(crate::i18n::t(
            "You'll hear one when a recording starts, when it ends and when your notes are ready. Turn them off any time in Settings, under Notifications.",
            cx,
        ))
        .localized_action(
            crate::i18n::t_resolved("Open settings", cx),
            move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    release_notes::open_route(this, Route::settings("notifications"), cx)
                });
            },
        )
        .sticky();
    toasts::show(toast, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_plays_one_start_and_one_end_and_a_failed_start_plays_neither() {
        let mut tunes = Tunes::default();
        let heard: Vec<_> = [
            (Phase::Idle, false),
            (Phase::Loading, false),
            (Phase::Loading, true),
            (Phase::Listening, true),
            (Phase::Listening, true),
            (Phase::Finalizing, true),
            (Phase::Finalizing, true),
            (Phase::Idle, false),
        ]
        .into_iter()
        .map(|(phase, held)| tunes.step(phase, held))
        .collect();
        assert_eq!(
            heard,
            [
                None,
                None,
                Some(STARTED),
                None,
                None,
                Some(ENDED),
                None,
                None
            ]
        );
        // A tick can miss the short phases.
        assert_eq!(tunes.step(Phase::Listening, true), Some(STARTED));
        assert_eq!(tunes.step(Phase::Idle, false), Some(ENDED));
        assert_eq!(tunes.step(Phase::Loading, false), None);
        assert_eq!(tunes.step(Phase::Failed, false), None);
        // A recording that breaks off says it needs you, not that it ended.
        assert_eq!(tunes.step(Phase::Listening, true), Some(STARTED));
        assert_eq!(tunes.step(Phase::Failed, false), None);
    }
}
