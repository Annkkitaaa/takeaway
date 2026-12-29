use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{body_string_contains, method, path},
};

use super::*;
use crate::product::local::tests::runtime;

/// A pretend Granola with twelve meetings from this week.
#[derive(Default)]
struct Pretend {
    free: bool,
    refuse_transcript_of: Option<&'static str>,
    limited: AtomicBool,
    expired: AtomicBool,
    transcripts: AtomicUsize,
    called: Mutex<Vec<String>>,
}

struct Tools(Arc<Pretend>);

fn meeting(id: usize) -> String {
    format!(
        r#"<meeting id="m{id}" title="Meeting {id}" date="Feb {}, 2026 7:30 PM UTC"><known_participants>Ada (note creator) from Acme &lt;ada@example.com&gt;</known_participants><summary>Decided {id}</summary></meeting>"#,
        id + 1
    )
}

impl Respond for Tools {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let pretend = &self.0;
        if pretend.expired.swap(false, Ordering::SeqCst) {
            return ResponseTemplate::new(401);
        }
        let body: Value = request.body_json().unwrap();
        let text = |text: String, error: bool| json!({"content": [{"type": "text", "text": text}], "isError": error});
        let arguments = &body["params"]["arguments"];
        let result = match body["method"].as_str().unwrap() {
            "notifications/initialized" => return ResponseTemplate::new(202),
            "initialize" => json!({"protocolVersion": "2025-03-26"}),
            "tools/list" if pretend.free => json!({"tools": [{"name": "get_meetings"}]}),
            "tools/list" => {
                json!({"tools": [{"name": "get_meetings"}, {"name": "get_meeting_transcript"}]})
            }
            _ => {
                let name = body["params"]["name"].as_str().unwrap();
                pretend.called.lock().unwrap().push(name.to_owned());
                match name {
                    "list_meetings" => {
                        let end = arguments["custom_end"].as_str().unwrap();
                        let recent = DateTime::parse_from_rfc3339(end).unwrap() > Utc::now();
                        let count = if recent { 12 } else { 0 };
                        let rows: String = (0..count).map(meeting).collect();
                        text(
                            format!(r#"<meetings_data count="{count}">{rows}</meetings_data>"#),
                            false,
                        )
                    }
                    "get_meetings" => {
                        if pretend.limited.swap(false, Ordering::SeqCst) {
                            text("Rate limit reached. Wait at least 1 second.".into(), true)
                        } else {
                            let ids = arguments["meeting_ids"].as_array().unwrap();
                            let rows: String = ids
                                .iter()
                                .map(|id| meeting(id.as_str().unwrap()[1..].parse().unwrap()))
                                .collect();
                            text(
                                format!(
                                    r#"<meetings_data count="{}">{rows}</meetings_data>"#,
                                    ids.len()
                                ),
                                false,
                            )
                        }
                    }
                    "get_meeting_transcript" => {
                        pretend.transcripts.fetch_add(1, Ordering::SeqCst);
                        if arguments["meeting_id"].as_str() == pretend.refuse_transcript_of {
                            text("Something went wrong".into(), true)
                        } else {
                            text(
                                json!({"transcript": "[00:00:15] Ada: Hello"}).to_string(),
                                false,
                            )
                        }
                    }
                    other => panic!("{other} is not a tool that reads meetings"),
                }
            }
        };
        let reply = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
        ResponseTemplate::new(200)
            .insert_header("mcp-session-id", "one")
            .set_body_raw(
                format!("event: message\ndata: {reply}\n\n"),
                "text/event-stream",
            )
    }
}

async fn server(pretend: &Arc<Pretend>) -> (MockServer, Addresses) {
    let server = MockServer::start().await;
    let tokens = json!({"access_token": "access", "refresh_token": "refresh"});
    for (address, reply) in [
        ("/oauth2/register", json!({"client_id": "client"})),
        ("/oauth2/token", tokens),
        ("/oauth2/revoke", json!({})),
    ] {
        Mock::given(method("POST"))
            .and(path(address))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/mcp"))
        .respond_with(Tools(pretend.clone()))
        .mount(&server)
        .await;
    let addresses = Addresses {
        tools: Url::parse(&format!("{}/mcp", server.uri())).unwrap(),
        auth: Url::parse(&server.uri()).unwrap(),
    };
    (server, addresses)
}

/// The browser: follows the sign-in page straight back with a code.
async fn browser(url: Url) -> Result<()> {
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap()
    };
    assert_eq!(param("code_challenge_method"), "S256");
    let back = format!(
        "{}?code=the-code&state={}",
        param("redirect_uri"),
        param("state")
    );
    tokio::spawn(async move { reqwest::get(back).await });
    Ok(())
}

async fn import(pretend: &Arc<Pretend>, runtime: &RuntimeHandle) -> (Outcome, Vec<Progress>) {
    let (server, addresses) = server(pretend).await;
    Mock::given(method("POST"))
        .and(path("/oauth2/revoke"))
        .and(body_string_contains("token=refresh"))
        .respond_with(ResponseTemplate::new(200))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    let seen = Mutex::new(Vec::new());
    let outcome = bring(
        addresses,
        runtime,
        browser,
        |progress| seen.lock().unwrap().push(progress),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    (outcome, seen.into_inner().unwrap())
}

#[tokio::test]
async fn everything_arrives_once_and_a_second_try_fetches_nothing_again() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let pretend = Arc::new(Pretend {
        limited: AtomicBool::new(true),
        expired: AtomicBool::new(true),
        ..Pretend::default()
    });
    let (outcome, progress) = import(&pretend, &runtime).await;
    let Outcome::Finished(result) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        (result.discovered, result.imported, result.errors),
        (12, 12, 0)
    );
    assert_eq!(
        progress.iter().map(|step| step.done).collect::<Vec<_>>(),
        [0, 0, 10, 12]
    );
    let (again, _) = import(&pretend, &runtime).await;
    let Outcome::Finished(again) = again else {
        panic!("{again:?}");
    };
    assert_eq!((again.imported, again.matched, again.errors), (0, 12, 0));
    assert_eq!(pretend.transcripts.load(Ordering::SeqCst), 12);
}

#[tokio::test]
async fn a_meeting_without_its_words_is_counted_and_comes_with_the_next_try() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let broken = Arc::new(Pretend {
        refuse_transcript_of: Some("m3"),
        ..Pretend::default()
    });
    let (outcome, _) = import(&broken, &runtime).await;
    let Outcome::Finished(result) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!((result.imported, result.errors), (11, 1));
    let (outcome, _) = import(&Arc::new(Pretend::default()), &runtime).await;
    let Outcome::Finished(result) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!((result.imported, result.matched, result.errors), (1, 11, 0));
}

#[tokio::test]
async fn the_free_plan_imports_nothing_and_says_so() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let pretend = Arc::new(Pretend {
        free: true,
        ..Pretend::default()
    });
    assert_eq!(import(&pretend, &runtime).await.0, Outcome::FreePlan);
    assert!(pretend.called.lock().unwrap().is_empty());
}

#[tokio::test]
async fn stopping_before_the_browser_comes_back_ends_the_import() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let (_server, addresses) = server(&Arc::default()).await;
    let cancel = CancellationToken::new();
    let outcome = bring(
        addresses,
        &runtime,
        |_| {
            cancel.cancel();
            async { Ok(()) }
        },
        |_| {},
        cancel.clone(),
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::Stopped);
}

#[test]
fn granolas_dates_keep_their_zone() {
    for (written, expected) in [
        ("Feb 4, 2026 7:30 PM UTC", "2026-02-04T19:30:00.000Z"),
        ("Jul 8, 2026 5:30 PM GMT+2", "2026-07-08T15:30:00.000Z"),
        ("Jul 8, 2026 5:30 PM GMT+5:30", "2026-07-08T12:00:00.000Z"),
        ("Jan 8, 2026 5:30 PM EST", "2026-01-08T22:30:00.000Z"),
        ("2026-11-18T16:01:00-05:00", "2026-11-18T21:01:00.000Z"),
    ] {
        assert_eq!(instant(written).as_deref(), Some(expected), "{written}");
    }
    assert_eq!(instant("sometime"), None);
}

#[test]
fn a_reply_is_found_in_json_and_in_an_event_stream() {
    let reply = r#"{"id":7,"result":{"ok":true}}"#;
    assert!(answer_to(reply, 7).is_some());
    assert!(answer_to(reply, 8).is_none());
    let stream =
        format!("data: {{\"method\":\"ping\"}}\r\n\r\nevent: message\r\ndata: {reply}\r\n\r\n");
    assert!(answer_to(&stream, 7).is_some());
}
