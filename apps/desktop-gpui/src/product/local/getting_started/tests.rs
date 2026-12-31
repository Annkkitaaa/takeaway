use desktop_runtime::{RuntimeHandle, ServiceError};

use super::{Shared, load, mark_recorded, mark_shared};
use crate::product::local::{data, tests::runtime};

async fn sql(runtime: &RuntimeHandle, statement: &'static str) {
    runtime
        .submit(move |services| async move {
            services
                .executor
                .execute(statement.into(), vec![])
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))
        })
        .unwrap()
        .receive()
        .await
        .unwrap();
}

async fn recorded(runtime: &RuntimeHandle, session: &str, transcript: &str, audio: bool) {
    let session = desktop_runtime::SessionId(session.into());
    mark_recorded(runtime, &session, transcript, audio)
        .await
        .unwrap();
}

async fn shared(runtime: &RuntimeHandle, session: &str, how: Shared) {
    let session = desktop_runtime::SessionId(session.into());
    mark_shared(runtime, &session, how).await.unwrap();
}

const NOTES: [&str; 2] = [
    "INSERT INTO sessions (id, title) VALUES ('notes', 'Notes')",
    "INSERT INTO session_documents (id, session_id, kind, body_format, body) VALUES ('d', 'notes', 'summary', 'markdown', 'Agreed')",
];

const SPOKEN: &str = "INSERT INTO transcripts (id, session_id, started_at_ms, words_json) SELECT 'spoken', id, 1, '[{\"text\":\"hi\"}]' FROM sessions WHERE id = 'own'";

#[tokio::test]
async fn a_new_setup_gets_the_card_and_a_recording_in_the_welcome_note_counts() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    assert_eq!(load(&runtime).await.unwrap(), None);
    data::complete_onboarding(&runtime).await.unwrap();
    // The note alone ticks nothing.
    let card = load(&runtime).await.unwrap().expect("a card");
    assert_eq!(card.done(), 0, "{card:?}");
    assert!(card.reminds);
    sql(
        &runtime,
        "INSERT INTO app_settings (id, value_json) VALUES ('notification_event', 'false')",
    )
    .await;
    assert!(!load(&runtime).await.unwrap().unwrap().reminds);
    // A recording made in the welcome note counts; exporting its own text doesn't.
    let welcome = data::complete_onboarding(&runtime).await.unwrap();
    recorded(&runtime, &welcome.0, "", true).await;
    shared(&runtime, &welcome.0, Shared::Ready).await;
    let card = load(&runtime).await.unwrap().unwrap();
    assert!(card.recorded && card.shared.is_none(), "{card:?}");
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_library_from_before_never_gets_the_card() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    sql(
        &runtime,
        "INSERT INTO sessions (id, title) VALUES ('own', 'Weekly sync')",
    )
    .await;
    data::complete_onboarding(&runtime).await.unwrap();
    assert_eq!(load(&runtime).await.unwrap(), None);
    runtime.shutdown().await.unwrap();
}

/// What 1.0.4 left behind once setup was done, with every note deleted or thrown away since.
#[tokio::test]
async fn setup_run_again_on_an_older_library_brings_no_card() {
    for before in [
        "INSERT INTO app_settings (id, value_json) VALUES ('onboarding_needed', 'false')",
        "INSERT INTO sessions (id, title, deleted_at) VALUES ('own', 'Old', '2026-12-01T00:00:00Z')",
    ] {
        let root = tempfile::tempdir().unwrap();
        let runtime = runtime(root.path()).await;
        sql(&runtime, before).await;
        data::complete_onboarding(&runtime).await.unwrap();
        assert_eq!(load(&runtime).await.unwrap(), None, "{before}");
        runtime.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn steps_tick_from_the_database_and_only_the_calendar_unticks() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    data::complete_onboarding(&runtime).await.unwrap();
    let load = || async { load(&runtime).await.unwrap().unwrap() };
    sql(
        &runtime,
        "INSERT INTO calendars (id, provider) VALUES ('c', 'apple')",
    )
    .await;
    sql(&runtime, "UPDATE calendars SET enabled = 1 WHERE id = 'c'").await;
    sql(
        &runtime,
        "INSERT INTO sessions (id, title) VALUES ('own', 'Test')",
    )
    .await;
    // An uploaded file is saved like a recording, and an import as itself: neither ticks.
    sql(&runtime, SPOKEN).await;
    sql(
        &runtime,
        "UPDATE transcripts SET source = 'batch_transcription'",
    )
    .await;
    sql(&runtime, "INSERT INTO transcripts (id, session_id, source, started_at_ms, words_json) VALUES ('up', 'own', 'import', 2, '[{\"text\":\"hi\"}]')").await;
    assert!(!load().await.recorded);
    // Nor does an empty recording.
    recorded(&runtime, "own", "none", false).await;
    assert!(!load().await.recorded);
    recorded(&runtime, "own", "spoken", false).await;
    for statement in NOTES {
        sql(&runtime, statement).await;
    }
    let card = load().await;
    assert!(card.calendar && card.recorded && !card.met, "{card:?}");
    // The app's own disconnect.
    crate::workspace::calendar_accounts::disconnect_apple_calendars(&runtime)
        .unwrap()
        .receive()
        .await
        .unwrap();
    sql(
        &runtime,
        "UPDATE sessions SET deleted_at = '2026-12-28T00:00:00Z' WHERE id = 'own'",
    )
    .await;
    let card = load().await;
    assert!(!card.calendar && card.recorded, "{card:?}");
    shared(&runtime, "notes", Shared::Ready).await;
    assert_eq!(load().await.shared, Some(Shared::Ready));
    shared(&runtime, "notes", Shared::Sent).await;
    shared(&runtime, "notes", Shared::Ready).await;
    assert_eq!(load().await.shared, Some(Shared::Sent));
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn hidden_or_finished_the_card_is_gone_for_good() {
    for hide in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let first = runtime(root.path()).await;
        data::complete_onboarding(&first).await.unwrap();
        if hide {
            super::hide(&first).await.unwrap();
        } else {
            sql(&first, "INSERT INTO calendars (id) VALUES ('c')").await;
            sql(&first, "UPDATE calendars SET enabled = 1").await;
            sql(
                &first,
                "INSERT INTO sessions (id, title, event_id) VALUES ('own', 'Review', 'e1')",
            )
            .await;
            recorded(&first, "own", "", true).await;
            for statement in NOTES {
                sql(&first, statement).await;
            }
            shared(&first, "notes", Shared::Sent).await;
        }
        assert_eq!(load(&first).await.unwrap(), None, "{hide}");
        first.shutdown().await.unwrap();
        let reopened = runtime(root.path()).await;
        // A later share or a disconnected calendar doesn't bring it back.
        sql(&reopened, "UPDATE calendars SET enabled = 0").await;
        shared(&reopened, "notes", Shared::Ready).await;
        assert_eq!(load(&reopened).await.unwrap(), None, "{hide}");
        reopened.shutdown().await.unwrap();
    }
}
