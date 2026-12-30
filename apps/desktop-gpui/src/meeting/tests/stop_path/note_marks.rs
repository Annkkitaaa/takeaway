//! What a person writes in My notes never stops Record, the transcript or the clean notes.

use super::*;
use crate::editor::{document::Document, model::EditorModel};

fn note(words: Value) -> String {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": words}]}).to_string()
}

fn struck() -> String {
    note(json!([
        {"type": "text", "text": "Ship on "},
        {"type": "text", "marks": [{"type": "strike"}], "text": "Friday"},
        {"type": "text", "text": " with Ada"},
    ]))
}

/// Typed key by key, as a person does.
fn typed(text: &str) -> String {
    let blank = json!({"type": "doc", "content": [{"type": "paragraph"}]}).to_string();
    let mut editor = EditorModel::new(Document::parse(blank.into()).unwrap());
    for key in text.chars() {
        editor
            .type_text(editor.selection.range(), &key.to_string())
            .unwrap();
    }
    editor.document.serialize_for_save().unwrap().to_string()
}

/// The editor reads the double tildes as strikethrough.
fn two_tildes() -> String {
    let body = typed("~~20 people and ~~30");
    assert!(body.contains("strike"), "{body}");
    body
}

#[test]
fn a_single_tilde_stays_as_typed() {
    let body = typed("~20 people and ~30");
    assert!(body.contains("~20 people and ~30"), "{body}");
    assert!(!body.contains("strike"), "{body}");
}

async fn write(fixture: &Fixture, session: &SessionId, body: &str) {
    write_as(fixture, session, "prosemirror_json", body).await;
}

async fn write_as(fixture: &Fixture, session: &SessionId, format: &str, body: &str) {
    let saved = fixture
        .sql(
            "UPDATE session_documents SET body_format = ?, body = ? WHERE session_id = ? AND kind = 'note' RETURNING id",
            vec![json!(format), json!(body), json!(session)],
        )
        .await;
    assert_eq!(saved.len(), 1);
}

async fn meeting() -> (Fixture, NetworkFixture, SessionId) {
    let fixture = Fixture::new().await;
    let server = provider_fixture().await;
    fixture
        .setting("current_stt_provider", json!("deepgram"))
        .await;
    fixture.setting("current_stt_model", json!("nova-3")).await;
    fixture.setting("spoken_languages", json!("[\"en\"]")).await;
    fixture
        .setting("ai_provider:stt:deepgram", json!({"base_url": server.url}))
        .await;
    fixture
        .setting("current_llm_provider", json!("custom"))
        .await;
    fixture.setting("current_llm_model", json!("fixture")).await;
    fixture
        .setting("ai_provider:llm:custom", json!({"base_url": server.url}))
        .await;
    let session = fixture
        .runtime
        .create_note("Launch".into())
        .unwrap()
        .receive()
        .await
        .unwrap()
        .summary
        .id;
    (fixture, server, session)
}

async fn record(fixture: &Fixture, server: &NetworkFixture, session: &SessionId) -> CaptureService {
    let capture = CaptureService::spawn(
        fixture.runtime.clone(),
        Arc::new(takeaway_audio_mock::MockAudio::new(1)),
        Arc::new(FixtureStorage(fixture.directory.clone())),
        fixture.providers(&server.url).start_resolver(),
    )
    .unwrap();
    capture
        .start(session.clone())
        .unwrap()
        .await
        .unwrap()
        .expect("Record did not start");
    recorded(&capture).await;
    capture
}

async fn stop(capture: CaptureService) {
    capture.stop().unwrap().await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while !matches!(capture.take_update().phase, Phase::Idle | Phase::Failed) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the meeting never finished");
}

/// The words Record keeps from the note, beside the transcript.
async fn assert_kept(fixture: &Fixture, session: &SessionId, words: &[&str]) {
    let rows = fixture
        .sql(
            "SELECT memo FROM transcripts WHERE session_id = ? AND deleted_at IS NULL",
            vec![json!(session)],
        )
        .await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let memo = rows[0]["memo"].as_str().unwrap();
    for word in words {
        assert!(memo.contains(word), "{word} is missing from {memo:?}");
    }
}

async fn assert_transcribed(fixture: &Fixture, server: &NetworkFixture, session: &SessionId) {
    // What Stop left behind, the app's own retry picks up.
    crate::meeting::recovery::retry_pending(
        &fixture.runtime,
        fixture.directory.clone(),
        Activities::default(),
        fixture.providers(&server.url).recovery_resolver(),
        HashSet::new(),
    )
    .await
    .unwrap();
    let transcript = transcript(fixture, session).await;
    assert!(transcript.contains("recovered"), "{transcript:?}");
}

/// The fixture says "recovered" only for recorded audio, never for live words.
async fn transcript(fixture: &Fixture, session: &SessionId) -> String {
    let rows = fixture
        .sql(
            "SELECT words_json FROM transcripts WHERE session_id = ? AND deleted_at IS NULL",
            vec![json!(session)],
        )
        .await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0]["words_json"].as_str().unwrap().to_owned()
}

/// Writes the clean notes, over the saved ones if there are any.
async fn write_clean_notes(
    fixture: &Fixture,
    server: &NetworkFixture,
    session: &SessionId,
) -> desktop_runtime::Result<Arc<str>> {
    let (saved, context) = crate::meeting::context::load(&fixture.runtime, session.clone())
        .await?
        .summary
        .unwrap();
    let views = fixture
        .providers(&server.url)
        .ai_services(Arc::new(|_| false))?;
    let written = views
        .ai
        .summarize(saved, context, CancellationToken::new(), Arc::new(|_| {}))
        .await?;
    Ok(written.body)
}

async fn assert_in_clean_notes(fixture: &Fixture, session: &SessionId, words: &[&str]) {
    let (_, context) = crate::meeting::context::load(&fixture.runtime, session.clone())
        .await
        .expect("the clean notes did not load the note")
        .summary
        .unwrap();
    let memo = context.user.post_meeting_memo;
    for word in words {
        assert!(memo.contains(word), "{word} is missing from {memo:?}");
    }
}

async fn record_starts(body: String, words: &[&str]) {
    let _lock = CAPTURE_TEST_LOCK.lock().await;
    let (fixture, server, session) = meeting().await;
    write(&fixture, &session, &body).await;
    let capture = record(&fixture, &server, &session).await;
    assert_kept(&fixture, &session, words).await;
    stop(capture).await;
    fixture.close().await;
}

/// The words are struck out during the meeting, so only the transcript depends on them.
async fn audio_is_transcribed(body: String) {
    let _lock = CAPTURE_TEST_LOCK.lock().await;
    let (fixture, server, session) = meeting().await;
    let capture = record(&fixture, &server, &session).await;
    write(&fixture, &session, &body).await;
    let early = transcript(&fixture, &session).await;
    assert!(
        !early.contains("recovered"),
        "sent before the word was struck out"
    );
    stop(capture).await;
    assert_transcribed(&fixture, &server, &session).await;
    fixture.close().await;
}

async fn clean_notes_have(body: String, words: &[&str]) {
    let fixture = Fixture::new().await;
    write(&fixture, &fixture.session, &body).await;
    assert_in_clean_notes(&fixture, &fixture.session, words).await;
    fixture.close().await;
}

const STRUCK: [&str; 3] = ["Ship on", "Friday", "with Ada"];
const TILDES: [&str; 2] = ["20 people and", "30"];

#[tokio::test]
async fn record_starts_with_a_struck_out_word() {
    record_starts(struck(), &STRUCK).await;
}

#[tokio::test]
async fn record_starts_with_two_typed_tildes() {
    record_starts(two_tildes(), &TILDES).await;
}

#[tokio::test]
async fn audio_is_transcribed_with_a_struck_out_word() {
    audio_is_transcribed(struck()).await;
}

#[tokio::test]
async fn audio_is_transcribed_with_two_typed_tildes() {
    audio_is_transcribed(two_tildes()).await;
}

#[tokio::test]
async fn clean_notes_have_a_struck_out_word() {
    clean_notes_have(struck(), &STRUCK).await;
}

#[tokio::test]
async fn clean_notes_have_two_typed_tildes() {
    clean_notes_have(two_tildes(), &TILDES).await;
}

#[tokio::test]
async fn other_marks_and_blocks_never_stop_a_meeting() {
    let _lock = CAPTURE_TEST_LOCK.lock().await;
    let text =
        |text: &str| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]});
    let marked = |mark: &str| {
        json!({"type": "paragraph", "content": [
            {"type": "text", "marks": [{"type": mark}], "text": "Friday"},
        ]})
    };
    // A table's cells and a file's name are not in the note's text yet, so only the words
    // around them are asked for.
    for (kind, block, word) in [
        ("highlight", marked("highlight"), "Friday"),
        ("underline", marked("underline"), "Friday"),
        (
            "mention",
            json!({"type": "paragraph", "content": [
                {"type": "mention-@", "attrs": {"id": "h1", "type": "human", "label": "Ada"}},
            ]}),
            "Ada",
        ),
        (
            "table",
            json!({"type": "table", "content": [{"type": "tableRow", "content": [
                {"type": "tableCell", "content": [text("Friday")]},
            ]}]}),
            "Ship it",
        ),
        (
            "attached file",
            json!({"type": "fileAttachment", "attrs": {"attachmentId": "a1", "name": "slides.pdf"}}),
            "Ship it",
        ),
    ] {
        println!("{kind}");
        let body = json!({"type": "doc", "content": [text("Ship it"), block]}).to_string();
        let words = ["Ship it", word];
        let (fixture, server, session) = meeting().await;
        write(&fixture, &session, &body).await;
        let capture = record(&fixture, &server, &session).await;
        assert_kept(&fixture, &session, &words).await;
        stop(capture).await;
        assert_transcribed(&fixture, &server, &session).await;
        assert_in_clean_notes(&fixture, &session, &words).await;
        fixture.close().await;
    }
}

/// The AI can strike a word out by itself. The next clean notes read the saved ones first.
#[tokio::test]
async fn clean_notes_are_written_again_over_a_struck_out_word() {
    let (fixture, server, session) = meeting().await;
    let saved = crate::meeting::ai::summary_document("Ship on ~~Friday~~ Monday").unwrap();
    assert!(saved.to_string().contains("strike"), "{saved}");
    fixture
        .sql(
            "INSERT INTO session_documents (id, session_id, kind, body_format, body) VALUES ('clean', ?, 'summary', 'prosemirror_json', ?)",
            vec![json!(session), json!(saved.to_string())],
        )
        .await;
    let written = write_clean_notes(&fixture, &server, &session)
        .await
        .expect("the clean notes were not written again");
    assert!(written.contains("fixture résumé"), "{written}");
    fixture.close().await;
}

#[tokio::test]
async fn a_meeting_leaves_the_note_exactly_as_it_was() {
    let _lock = CAPTURE_TEST_LOCK.lock().await;
    // The spaces show a note that was only read, never written back.
    let struck = struck().replace("\"type\":", "\"type\" : ");
    let mut deep = json!({"type": "paragraph", "content": [{"type": "text", "text": "Friday"}]});
    for _ in 0..40 {
        deep = json!({"type": "bulletList", "content": [{"type": "listItem", "content": [deep]}]});
    }
    let deep = json!({"type": "doc", "content": [deep]}).to_string();
    let cut_off = struck[..struck.len() / 2].to_owned();
    for (kind, format, body, opens) in [
        ("struck out", "prosemirror_json", struck, true),
        ("40 lists deep", "prosemirror_json", deep, false),
        ("cut off", "prosemirror_json", cut_off, false),
        ("only spaces", "prosemirror_json", "   ".to_owned(), false),
        (
            "unknown format",
            "fixture",
            "Ship on Friday".to_owned(),
            false,
        ),
    ] {
        println!("{kind}");
        let (fixture, server, session) = meeting().await;
        write_as(&fixture, &session, format, &body).await;
        let capture = record(&fixture, &server, &session).await;
        stop(capture).await;
        assert_transcribed(&fixture, &server, &session).await;
        let written = write_clean_notes(&fixture, &server, &session).await;
        if opens {
            written.expect("the clean notes were not written");
        }

        let rows = fixture
            .sql(
                "SELECT body_format, body FROM session_documents WHERE session_id = ? AND kind = 'note' AND deleted_at IS NULL",
                vec![json!(session)],
            )
            .await;
        assert_eq!(rows, [json!({"body_format": format, "body": body})]);
        match Document::parse(body.into()) {
            Ok(_) => assert!(opens, "{kind} opens in the editor now"),
            Err(error) => assert!(!opens && error.starts_with("Invalid JSON: "), "{error}"),
        }
        fixture.close().await;
    }
}
