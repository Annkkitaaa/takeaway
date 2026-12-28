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

/// Notes worth sharing: a note with clean notes that isn't locked.
const CLEAN: &str = "FROM sessions s JOIN session_documents d ON d.session_id = s.id \
    AND d.deleted_at IS NULL AND d.kind = 'summary' \
    WHERE s.deleted_at IS NULL AND s.locked = 0 \
    AND (instr(d.body, '\"text\"') > 0 OR (d.body_format = 'markdown' AND trim(d.body) <> ''))";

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
    let (recorded, met) = (saved_true("recorded"), saved_true("met"));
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
            let share = match shared {
                Some(_) => Vec::new(),
                None => found(format!(
                    "SELECT s.id {CLEAN} ORDER BY s.created_at DESC, s.id LIMIT 1"
                ))
                .await
                .map_err(failure)?,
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
    if card.done() == 4 {
        hide(runtime).await?;
        return Ok(None);
    }
    Ok(Some(card))
}

/// Changes the saved value, only while there is a card.
async fn update(runtime: &RuntimeHandle, change: String, params: Vec<Value>) -> Result<()> {
    runtime
        .submit(move |services| async move {
            services
                .executor
                .execute(
                    format!(
                        "UPDATE app_settings SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), value_json = {change} \
                         AND id = '{KEY}' AND json_valid(value_json) AND json_type(value_json) = 'object' RETURNING id"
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

/// A recording finished on this Mac. An empty one, with no audio kept and no words, marks
/// nothing. On a calendar note it is also the first meeting.
pub async fn mark_recorded(
    runtime: &RuntimeHandle,
    session: &SessionId,
    transcript: &str,
    audio: bool,
) -> Result<()> {
    update(
        runtime,
        "json_set(value_json, '$.recorded', json('true'), '$.met', json(CASE WHEN \
             json_extract(value_json, '$.met') OR EXISTS (SELECT 1 FROM sessions WHERE id = ? AND COALESCE(event_id, '') <> '') \
             THEN 'true' ELSE 'false' END)) \
         WHERE (? OR EXISTS (SELECT 1 FROM transcripts WHERE id = ? AND octet_length(words_json) > 2))"
            .into(),
        vec![json!(session.0), json!(audio), json!(transcript)],
    )
    .await
}

pub async fn hide(runtime: &RuntimeHandle) -> Result<()> {
    update(runtime, "'false' WHERE 1".into(), vec![]).await
}

/// A note left the app. Only clean notes count, so exporting the welcome note alone doesn't.
pub async fn mark_shared(runtime: &RuntimeHandle, session: &SessionId, how: Shared) -> Result<()> {
    // A later draft doesn't take back that something was sent.
    let value = match how {
        Shared::Sent => "'sent'",
        Shared::Ready => "COALESCE(json_extract(value_json, '$.shared'), 'ready')",
    };
    update(
        runtime,
        format!(
            "json_set(value_json, '$.shared', {value}) WHERE EXISTS (SELECT 1 {CLEAN} AND s.id = ?)"
        ),
        vec![json!(session.0)],
    )
    .await
}

#[cfg(test)]
mod tests;
