//! The getting started card's state. Ticks come from what the database holds, and one saved
//! value says who gets the card: an object while it shows, `false` once hidden or finished.

use desktop_runtime::{Result, RuntimeHandle, SessionId};
use serde_json::{Value, json};

use super::{data, failure};
use crate::meeting::config::preferences;

pub const KEY: &str = "getting_started";

/// How the first notes left the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shared {
    /// Slack or Zapier took them.
    Sent,
    /// A draft was opened or a file written; whether it was sent can't be known.
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub calendar: bool,
    pub recorded: bool,
    pub shared: Option<Shared>,
    pub met: bool,
    /// The newest open note with clean notes, which step 3 opens.
    pub share_note: Option<SessionId>,
    /// The reminder before a meeting is on.
    pub reminds: bool,
    /// The notes model is the user's own.
    pub own_model: bool,
}

impl Card {
    pub fn done(&self) -> usize {
        [
            self.calendar,
            self.recorded,
            self.shared.is_some(),
            self.met,
        ]
        .into_iter()
        .filter(|done| *done)
        .count()
    }
}

/// A transcript with words in a note this Mac recorded, the welcome note included: its own text
/// asks people to record in it. An uploaded file is saved like a recording, hence the mark.
const RECORDING: &str = "SELECT 1 AS found FROM transcripts t JOIN sessions s ON s.id = t.session_id AND s.deleted_at IS NULL \
    WHERE t.deleted_at IS NULL AND octet_length(t.words_json) > 2 \
    AND COALESCE(t.source, '') NOT IN ('import', 'subtitle_import') \
    AND EXISTS (SELECT 1 FROM app_settings g, json_each(g.value_json) k \
        WHERE g.id = 'getting_started' AND k.key = 'captured:' || t.session_id)";

const SHAREABLE: &str = "SELECT s.id FROM sessions s JOIN session_documents d ON d.session_id = s.id \
    AND d.deleted_at IS NULL AND d.kind = 'summary' \
    WHERE s.deleted_at IS NULL AND s.locked = 0 \
    AND (instr(d.body, '\"text\"') > 0 OR (d.body_format = 'markdown' AND trim(d.body) <> '')) \
    ORDER BY s.created_at DESC, s.id LIMIT 1";

/// `None` when there is no card to show. Saves what has been done, so deleting the test note
/// doesn't untick it; only the calendar follows the state of now.
pub async fn load(runtime: &RuntimeHandle) -> Result<Option<Card>> {
    let Some(Value::Object(saved)) = data::setting_value(runtime, KEY.into()).await? else {
        return Ok(None);
    };
    let settings = preferences(runtime).await?;
    let on = |key: &str| {
        settings.value(key).as_bool().unwrap_or_else(|| {
            crate::product::settings::definition(key)
                .ok()
                .and_then(|definition| definition.default.as_bool())
                .unwrap_or(false)
        })
    };
    let reminds = !on("notification_disabled") && on("notification_event");
    let provider = settings.text("current_llm_provider");
    let own_model = !provider.is_empty() && provider != "takeaway";
    let saved_true = |key: &str| saved.get(key) == Some(&Value::Bool(true));
    let (was_recorded, was_met) = (saved_true("recorded"), saved_true("met"));
    let shared = match saved.get("shared").and_then(Value::as_str) {
        Some("sent") => Some(Shared::Sent),
        Some("ready") => Some(Shared::Ready),
        _ => None,
    };
    let mut card = runtime
        .submit(move |services| async move {
            let found = |sql: String| services.executor.execute(sql, vec![]);
            let calendar = found(
                "SELECT 1 AS found FROM calendars WHERE enabled = 1 AND deleted_at IS NULL LIMIT 1"
                    .into(),
            )
            .await
            .map_err(failure)?;
            // What is saved as done is not asked for again.
            let recorded = was_recorded
                || !found(format!("{RECORDING} LIMIT 1"))
                    .await
                    .map_err(failure)?
                    .is_empty();
            let met = was_met
                || !found(format!(
                    "{RECORDING} AND COALESCE(s.event_id, '') <> '' LIMIT 1"
                ))
                .await
                .map_err(failure)?
                .is_empty();
            let share = match shared {
                Some(_) => Vec::new(),
                None => found(SHAREABLE.into()).await.map_err(failure)?,
            };
            Ok(Card {
                calendar: !calendar.is_empty(),
                recorded,
                met,
                shared,
                share_note: share
                    .first()
                    .and_then(|row| row["id"].as_str())
                    .map(|id| SessionId(id.into())),
                ..Card::default()
            })
        })?
        .receive()
        .await?;
    card.reminds = reminds;
    card.own_model = own_model;
    let newly = (card.recorded && !was_recorded) || (card.met && !was_met);
    if card.done() == 4 {
        hide(runtime).await?;
        return Ok(None);
    }
    if newly {
        update(
            runtime,
            "json_set(value_json, '$.recorded', json(?), '$.met', json(?))",
            vec![
                json!(card.recorded.to_string()),
                json!(card.met.to_string()),
            ],
        )
        .await?;
    }
    Ok(Some(card))
}

/// Changes the saved value, only while there is a card.
async fn update(
    runtime: &RuntimeHandle,
    value: &'static str,
    mut params: Vec<Value>,
) -> Result<()> {
    params.push(json!(KEY));
    runtime
        .submit(move |services| async move {
            services
                .executor
                .execute(
                    format!(
                        "UPDATE app_settings SET value_json = {value}, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
                         WHERE id = ? AND json_valid(value_json) AND json_type(value_json) = 'object' RETURNING id"
                    ),
                    params,
                )
                .await
                .map_err(failure)?;
            Ok(())
        })?
        .receive()
        .await
}

/// This Mac started recording into a note.
pub async fn mark_captured(runtime: &RuntimeHandle, session: &SessionId) -> Result<()> {
    update(
        runtime,
        "json_set(value_json, '$.\"captured:' || ? || '\"', json('true'))",
        vec![json!(session.0)],
    )
    .await
}

pub async fn hide(runtime: &RuntimeHandle) -> Result<()> {
    update(runtime, "'false'", vec![]).await
}

pub async fn mark_shared(runtime: &RuntimeHandle, how: Shared) -> Result<()> {
    // A later draft doesn't take back that something was sent.
    let value = match how {
        Shared::Sent => "json_set(value_json, '$.shared', 'sent')",
        Shared::Ready => {
            "json_set(value_json, '$.shared', COALESCE(json_extract(value_json, '$.shared'), 'ready'))"
        }
    };
    update(runtime, value, vec![]).await
}
