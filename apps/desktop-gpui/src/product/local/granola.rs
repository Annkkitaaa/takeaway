//! Copies a person's Granola meetings into Takeaway after they sign in to Granola once.
//!
//! The sign-in lasts for one import: its tokens stay in memory and are given back at the end.
//! Only tools that read are ever called.

mod replies;

use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use desktop_runtime::{CancellationToken, Result, RuntimeHandle, ServiceError};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::watch};

use super::imports::{self, ImportResult, TextFile};
use crate::product::platform::{ids::pkce, wait_for_code};
use replies::{Line, Listing, Meeting};

const SIGN_IN_WINDOW: Duration = Duration::from_secs(15 * 60);
/// Granola allows five calls a second.
const BETWEEN_CALLS: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 220 });
const RATE_LIMIT_WAIT: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 2000 });
const RATE_LIMIT_TRIES: u32 = 6;
const BATCH: usize = 10;
const MAX_REPLY: usize = 32 * 1024 * 1024;
/// Before Granola's first release.
const FIRST_DAY: &str = "2023-01-01T00:00:00Z";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    /// The newest arrival's title and date.
    pub latest: Option<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Granola's free plan shares neither old meetings nor transcripts with other apps.
    FreePlan,
    Finished(ImportResult),
    /// What arrived before the stop stays.
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Starting,
    Open(Url),
    Moving(Progress),
}

fn failure(message: &'static str) -> ServiceError {
    ServiceError::Failed(message.into())
}

const UNREACHABLE: &str = "Takeaway couldn't reach Granola. Check your connection and try again.";
const UNREADABLE: &str = "Granola sent something Takeaway couldn't read. Use a file instead.";
const NOT_FINISHED: &str = "Sign-in to Granola wasn't finished. Try again.";

#[derive(Clone)]
struct Addresses {
    tools: Url,
    auth: Url,
}

impl Addresses {
    fn live() -> Result<Self> {
        Ok(Self {
            tools: Url::parse("https://mcp.granola.ai/mcp").map_err(|_| failure(UNREACHABLE))?,
            auth: Url::parse("https://mcp-auth.granola.ai").map_err(|_| failure(UNREACHABLE))?,
        })
    }

    fn auth(&self, path: &str) -> Result<Url> {
        self.auth.join(path).map_err(|_| failure(UNREACHABLE))
    }
}

/// Steps go to the page, which opens the browser; the work outlives the page.
pub async fn bring_everything(
    runtime: RuntimeHandle,
    steps: watch::Sender<Step>,
    cancel: CancellationToken,
) -> Result<Outcome> {
    let addresses = Addresses::live()?;
    let inner = runtime.clone();
    runtime
        .service(move |services| async move {
            let open = |url: Url| {
                steps.send_replace(Step::Open(url));
                std::future::ready(Ok(()))
            };
            let progress = |progress: Progress| {
                steps.send_replace(Step::Moving(progress));
            };
            tokio::select! {
                () = services.shutdown_requested.cancelled() => Err(ServiceError::Cancelled),
                outcome = bring(addresses, &inner, open, progress, cancel) => outcome,
            }
        })?
        .receive()
        .await
}

async fn bring<F>(
    addresses: Addresses,
    runtime: &RuntimeHandle,
    open: impl FnOnce(Url) -> F,
    progress: impl Fn(Progress),
    cancel: CancellationToken,
) -> Result<Outcome>
where
    F: Future<Output = Result<()>>,
{
    let mut granola = tokio::select! {
        () = cancel.cancelled() => return Ok(Outcome::Stopped),
        granola = Granola::sign_in(addresses, open) => granola?,
    };
    progress(Progress::default());
    let outcome = tokio::select! {
        () = cancel.cancelled() => Ok(Outcome::Stopped),
        outcome = copy(&mut granola, runtime, progress) => outcome,
    };
    granola.sign_out().await;
    outcome
}

async fn copy(
    granola: &mut Granola,
    runtime: &RuntimeHandle,
    progress: impl Fn(Progress),
) -> Result<Outcome> {
    let mut totals = ImportResult::default();
    if !granola.start().await? {
        return Ok(Outcome::FreePlan);
    }
    let listed = granola.list().await?;
    let here = imports::already_here(runtime, "granola", &listed).await?;
    let missing: Vec<String> = listed
        .iter()
        .filter(|id| !here.contains(*id))
        .cloned()
        .collect();
    totals.discovered = listed.len() as i64;
    totals.matched = here.len() as i64;
    let mut state = Progress {
        done: here.len(),
        total: listed.len(),
        latest: None,
    };
    progress(state.clone());
    for ids in missing.chunks(BATCH) {
        let mut records = Vec::new();
        for meeting in granola.meetings(ids).await? {
            // A meeting whose words can't be fetched now is left for the next try.
            let Ok(lines) = granola.transcript(&meeting.id).await else {
                continue;
            };
            state.latest = Some((meeting.title.clone(), day(&meeting.date)));
            records.push(record(&meeting, &lines));
        }
        totals.errors += (ids.len() - records.len()) as i64;
        if !records.is_empty() {
            let batch = imports::run(
                runtime,
                "granola",
                vec![TextFile {
                    path: "granola.json".into(),
                    content: json!({ "meetings": records }).to_string(),
                }],
            )
            .await?;
            totals.imported += batch.imported;
            totals.matched += batch.matched + batch.conflicts;
            totals.errors += batch.errors;
        }
        state.done += ids.len();
        progress(state.clone());
    }
    Ok(Outcome::Finished(totals))
}

/// The meeting in the shape the file import already reads.
fn record(meeting: &Meeting, lines: &[Line]) -> Value {
    let mut record = json!({
        "id": meeting.id,
        "title": if meeting.title.trim().is_empty() { "Untitled" } else { &meeting.title },
        "notes": meeting.notes,
        "participants": meeting.people.iter().map(|(name, email)| json!({"name": name, "email": email})).collect::<Vec<_>>(),
    });
    if let Some(date) = instant(&meeting.date) {
        record["date"] = json!(date);
    }
    if !meeting.summary.is_empty() {
        record["summary"] = json!(meeting.summary);
    }
    if !lines.is_empty() {
        let mut last = 0;
        record["transcript"] = lines
            .iter()
            .map(|line| {
                let start = line.start_ms.unwrap_or(last).max(last);
                last = start + 1;
                json!({"speaker": line.speaker, "text": line.text, "start_ms": start, "end_ms": last})
            })
            .collect();
    }
    record
}

/// Granola writes `Feb 4, 2026 7:30 PM`, sometimes with a zone, or an ISO instant.
fn instant(date: &str) -> Option<String> {
    let date = date.trim();
    let iso = |date: DateTime<Utc>| date.to_rfc3339_opts(SecondsFormat::Millis, true);
    if let Ok(date) = DateTime::parse_from_rfc3339(date) {
        return Some(iso(date.with_timezone(&Utc)));
    }
    let local = |text: &str| NaiveDateTime::parse_from_str(text, "%b %d, %Y %I:%M %p").ok();
    if let Some(date) = local(date) {
        return Some(iso(Local
            .from_local_datetime(&date)
            .earliest()?
            .with_timezone(&Utc)));
    }
    let (written, zone) = date.rsplit_once(' ')?;
    let written = local(written)?;
    Some(match offset(zone) {
        Some(zone) => iso(zone
            .from_local_datetime(&written)
            .earliest()?
            .with_timezone(&Utc)),
        None => iso(Local
            .from_local_datetime(&written)
            .earliest()?
            .with_timezone(&Utc)),
    })
}

/// `14 October`, or nothing when the date can't be read.
fn day(date: &str) -> String {
    instant(date)
        .and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
        .map(|date| date.with_timezone(&Local).format("%-d %B").to_string())
        .unwrap_or_default()
}

fn offset(zone: &str) -> Option<FixedOffset> {
    let hours = match zone {
        "UTC" | "GMT" | "Z" => 0,
        "EST" | "CDT" => -5,
        "EDT" => -4,
        "CST" | "MDT" => -6,
        "MST" | "PDT" => -7,
        "PST" | "AKDT" => -8,
        "AKST" => -9,
        "HST" => -10,
        _ => {
            let zone = zone
                .strip_prefix("GMT")
                .or_else(|| zone.strip_prefix("UTC"))?;
            let sign = match zone.chars().next()? {
                '+' => 1,
                '-' => -1,
                _ => return None,
            };
            let (hours, minutes) = zone[1..].split_once(':').unwrap_or((&zone[1..], "0"));
            let minutes =
                hours.parse::<i32>().ok()?.checked_mul(60)? + minutes.parse::<i32>().ok()?;
            return FixedOffset::east_opt(sign * minutes.checked_mul(60)?);
        }
    };
    FixedOffset::east_opt(hours * 3600)
}

#[derive(Deserialize)]
struct Registered {
    client_id: String,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
}

struct Granola {
    addresses: Addresses,
    client: reqwest::Client,
    client_id: String,
    tokens: Tokens,
    session: Option<String>,
    calls: u64,
}

enum Reply {
    Text(String),
    Refused(String),
}

impl Granola {
    async fn sign_in<F>(addresses: Addresses, open: impl FnOnce(Url) -> F) -> Result<Self>
    where
        F: Future<Output = Result<()>>,
    {
        // Codes and tokens must never follow a redirect to another address.
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| failure(UNREACHABLE))?;
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| failure(NOT_FINISHED))?;
        let port = listener
            .local_addr()
            .map_err(|_| failure(NOT_FINISHED))?
            .port();
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let registered: Registered = answer(client.post(addresses.auth("/oauth2/register")?).json(
            &json!({
                "client_name": "Takeaway",
                "redirect_uris": [redirect],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }),
        ))
        .await?;
        let (verifier, challenge) = pkce();
        let state = uuid::Uuid::new_v4().to_string();
        let mut url = addresses.auth("/oauth2/authorize")?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &registered.client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("scope", "openid offline_access")
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", addresses.tools.as_str());
        open(url).await?;
        let code = tokio::time::timeout(SIGN_IN_WINDOW, wait_for_code(&listener, &state))
            .await
            .map_err(|_| failure(NOT_FINISHED))??;
        let tokens = answer(client.post(addresses.auth("/oauth2/token")?).form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("client_id", registered.client_id.as_str()),
            ("code_verifier", verifier.as_str()),
            ("resource", addresses.tools.as_str()),
        ]))
        .await?;
        Ok(Self {
            addresses,
            client,
            client_id: registered.client_id,
            tokens,
            session: None,
            calls: 0,
        })
    }

    async fn refresh(&mut self) -> Result<()> {
        let refresh = self
            .tokens
            .refresh_token
            .take()
            .ok_or_else(|| failure(NOT_FINISHED))?;
        let mut tokens: Tokens = answer(
            self.client
                .post(self.addresses.auth("/oauth2/token")?)
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh.as_str()),
                    ("client_id", self.client_id.as_str()),
                    ("resource", self.addresses.tools.as_str()),
                ]),
        )
        .await?;
        tokens.refresh_token = tokens.refresh_token.or(Some(refresh));
        self.tokens = tokens;
        Ok(())
    }

    /// Best effort: the tokens are dropped here either way.
    async fn sign_out(self) {
        let Ok(url) = self.addresses.auth("/oauth2/revoke") else {
            return;
        };
        let token = self
            .tokens
            .refresh_token
            .unwrap_or(self.tokens.access_token);
        let _ = self
            .client
            .post(url)
            .form(&[
                ("token", token.as_str()),
                ("client_id", self.client_id.as_str()),
            ])
            .timeout(Duration::from_secs(10))
            .send()
            .await;
    }

    /// Opens the session. False on a plan that keeps transcripts from other apps.
    async fn start(&mut self) -> Result<bool> {
        self.call(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "Takeaway", "version": env!("CARGO_PKG_VERSION")},
            }),
        )
        .await?;
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        let mut cursor = Value::Null;
        for _ in 0..20 {
            let params = if cursor.is_null() {
                json!({})
            } else {
                json!({"cursor": cursor})
            };
            let page = self.call("tools/list", params).await?;
            let tools = page["tools"]
                .as_array()
                .ok_or_else(|| failure(UNREADABLE))?;
            if tools
                .iter()
                .any(|tool| tool["name"] == "get_meeting_transcript")
            {
                return Ok(true);
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        Ok(false)
    }

    /// Every meeting's id, newest month first. A month Granola cuts short is asked for in halves.
    async fn list(&mut self) -> Result<Vec<String>> {
        let first = DateTime::parse_from_rfc3339(FIRST_DAY)
            .map_err(|_| failure(UNREADABLE))?
            .with_timezone(&Utc);
        let mut end = Utc::now() + chrono::Duration::days(1);
        let mut windows = Vec::new();
        while end > first {
            let start = (end - chrono::Duration::days(30)).max(first);
            windows.push((start, end));
            end = start;
        }
        windows.reverse();
        let mut ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        while let Some((start, end)) = windows.pop() {
            let iso = |date: DateTime<Utc>| date.to_rfc3339_opts(SecondsFormat::Millis, true);
            let reply = self
                .tool(
                    "list_meetings",
                    json!({"time_range": "custom", "custom_start": iso(start), "custom_end": iso(end)}),
                )
                .await?;
            let Reply::Text(text) = reply else {
                return Err(failure(UNREADABLE));
            };
            match replies::meetings(&text) {
                Listing::Whole(found) => ids.extend(
                    found
                        .into_iter()
                        .map(|meeting| meeting.id)
                        .filter(|id| seen.insert(id.clone())),
                ),
                Listing::Partial if end - start > chrono::Duration::hours(1) => {
                    let middle = start + (end - start) / 2;
                    windows.push((start, middle));
                    windows.push((middle, end));
                }
                Listing::Partial | Listing::Unreadable => return Err(failure(UNREADABLE)),
            }
        }
        Ok(ids)
    }

    async fn meetings(&mut self, ids: &[String]) -> Result<Vec<Meeting>> {
        let Reply::Text(text) = self
            .tool("get_meetings", json!({"meeting_ids": ids}))
            .await?
        else {
            return Err(failure(UNREADABLE));
        };
        match replies::meetings(&text) {
            Listing::Whole(mut found) => {
                found.retain(|meeting| ids.contains(&meeting.id));
                Ok(found)
            }
            Listing::Partial | Listing::Unreadable => Err(failure(UNREADABLE)),
        }
    }

    /// Empty when the meeting has no transcript.
    async fn transcript(&mut self, id: &str) -> Result<Vec<Line>> {
        match self
            .tool("get_meeting_transcript", json!({"meeting_id": id}))
            .await?
        {
            Reply::Text(text) => Ok(replies::transcript(
                serde_json::from_str::<Value>(&text)
                    .ok()
                    .as_ref()
                    .and_then(|value| value["transcript"].as_str())
                    .unwrap_or(&text),
            )),
            Reply::Refused(why) if why.to_lowercase().contains("no transcript") => Ok(Vec::new()),
            Reply::Refused(_) => Err(failure(UNREADABLE)),
        }
    }

    async fn tool(&mut self, name: &str, arguments: Value) -> Result<Reply> {
        for attempt in 0..RATE_LIMIT_TRIES {
            tokio::time::sleep(BETWEEN_CALLS).await;
            let result = self
                .call("tools/call", json!({"name": name, "arguments": arguments}))
                .await?;
            let text = result["content"]
                .as_array()
                .ok_or_else(|| failure(UNREADABLE))?
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if result["isError"] != true {
                return Ok(Reply::Text(text));
            }
            if !text.to_lowercase().contains("rate limit") {
                return Ok(Reply::Refused(text));
            }
            tokio::time::sleep(RATE_LIMIT_WAIT * 2u32.pow(attempt)).await;
        }
        Err(failure(
            "Granola asked Takeaway to slow down. Try again in a few minutes and it carries on from here.",
        ))
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.calls += 1;
        let id = self.calls;
        let body = self
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        answer_to(&body, id)
            .and_then(|mut reply| reply.get_mut("result").map(Value::take))
            .ok_or_else(|| failure(UNREADABLE))
    }

    async fn send(&mut self, message: &Value) -> Result<String> {
        let mut response = self.post(message).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            self.refresh().await?;
            response = self.post(message).await?;
        }
        if !response.status().is_success() {
            return Err(failure(UNREACHABLE));
        }
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| failure(UNREACHABLE))? {
            if body.len() + chunk.len() > MAX_REPLY {
                return Err(failure(UNREADABLE));
            }
            body.extend_from_slice(&chunk);
        }
        String::from_utf8(body).map_err(|_| failure(UNREADABLE))
    }

    async fn post(&self, message: &Value) -> Result<reqwest::Response> {
        let mut request = self
            .client
            .post(self.addresses.tools.clone())
            .bearer_auth(&self.tokens.access_token)
            .header("Accept", "application/json, text/event-stream")
            .json(message);
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        request.send().await.map_err(|_| failure(UNREACHABLE))
    }
}

async fn answer<T: serde::de::DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T> {
    let response = request.send().await.map_err(|_| failure(UNREACHABLE))?;
    if !response.status().is_success() {
        return Err(failure(NOT_FINISHED));
    }
    response.json().await.map_err(|_| failure(NOT_FINISHED))
}

/// The reply to call `id`, sent as plain JSON or as an event stream.
fn answer_to(body: &str, id: u64) -> Option<Value> {
    let ours = |text: &str| {
        serde_json::from_str::<Value>(text)
            .ok()
            .filter(|value| value["id"] == id)
    };
    ours(body).or_else(|| {
        body.replace("\r\n", "\n").split("\n\n").find_map(|event| {
            let data: Vec<_> = event
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(|line| line.strip_prefix(' ').unwrap_or(line))
                .collect();
            ours(&data.join("\n"))
        })
    })
}

#[cfg(test)]
mod tests;
