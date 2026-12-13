use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::ai::provider::{
    AiError, ChatRequest, Completion, Provider, ReasoningMode, map_http_error,
};
use crate::ai::sse::SseParser;
use crate::dto::KeyTestResultDto;

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DATA_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const TOTAL_REQUEST_TIMEOUT: Duration = Duration::from_secs(180);

/// Waits before re-sending a request that OpenRouter answered with 401.
/// OpenRouter intermittently answers 401 ("User not found.") for a valid key, so one 401 is
/// not proof that the key is wrong; only a 401 that survives these retries is reported.
#[cfg(not(test))]
const UNAUTHORIZED_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(500), Duration::from_millis(1500)];
#[cfg(test)]
const UNAUTHORIZED_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(10), Duration::from_millis(10)];

const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;
const MAX_KEY_BODY_BYTES: usize = 64 * 1024;
const MAX_MODELS_BODY_BYTES: usize = 8 * 1024 * 1024;

/// OpenAI-compatible streaming client configured by URL, headers, and extra body fields.
/// Configured for OpenRouter in Phase 1; covers OpenAI, Groq, Gemini, LM Studio and Ollama later.
#[derive(Clone)]
pub struct ChatClient {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    extra_headers: Vec<(String, String)>,
    extra_body: Map<String, Value>,
}

impl ChatClient {
    pub fn openrouter(
        api_key: String,
        deny_data_collection: bool,
        require_zdr: bool,
    ) -> Result<Self, AiError> {
        let client = build_http_client()?;
        let mut extra_body = Map::new();
        let mut provider = Map::new();
        if deny_data_collection {
            provider.insert("data_collection".to_string(), json!("deny"));
        }
        if require_zdr {
            provider.insert("zdr".to_string(), json!(true));
        }
        if !provider.is_empty() {
            extra_body.insert("provider".to_string(), Value::Object(provider));
        }

        Ok(Self {
            client,
            base_url: OPENROUTER_BASE_URL.to_string(),
            api_key,
            extra_headers: vec![("X-OpenRouter-Title".to_string(), "Redline".to_string())],
            extra_body,
        })
    }

    /// Builds the OpenAI-compatible streaming JSON payload.
    /// Deliberately omits `temperature` (unsupported by Haiku 5.5 and GPT-6 Luna).
    pub fn build_request_body(&self, req: &ChatRequest) -> Value {
        let mut body = Map::new();
        body.insert("model".to_string(), json!(req.model));
        body.insert(
            "messages".to_string(),
            json!([
                { "role": "system", "content": req.system },
                { "role": "user", "content": req.user }
            ]),
        );
        body.insert("stream".to_string(), json!(true));
        body.insert("max_tokens".to_string(), json!(req.max_tokens));

        match &req.reasoning {
            ReasoningMode::Omit => {}
            ReasoningMode::EffortNone => {
                body.insert("reasoning".to_string(), json!({ "effort": "none" }));
            }
            ReasoningMode::Disabled => {
                body.insert("reasoning".to_string(), json!({ "enabled": false }));
            }
            ReasoningMode::LowestEffort(effort) => {
                body.insert("reasoning".to_string(), json!({ "effort": effort }));
            }
        }

        for (k, v) in &self.extra_body {
            body.insert(k.clone(), v.clone());
        }

        Value::Object(body)
    }
}

fn build_http_client() -> Result<reqwest::Client, AiError> {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(DATA_IDLE_TIMEOUT)
        .timeout(TOTAL_REQUEST_TIMEOUT)
        .build()
        .map_err(|err| AiError::TimeoutOrNetwork {
            message: Some(err.to_string()),
        })
}

/// Sends the request `build` produces, re-sending it after each `UNAUTHORIZED_RETRY_DELAYS`
/// pause while the answer is 401. Nothing has been streamed or billed at that point.
async fn send_retrying_unauthorized(
    build: impl Fn() -> reqwest::RequestBuilder,
) -> Result<reqwest::Response, AiError> {
    let mut delays = UNAUTHORIZED_RETRY_DELAYS.iter();
    loop {
        let response = build()
            .send()
            .await
            .map_err(|err| AiError::TimeoutOrNetwork {
                message: Some(err.to_string()),
            })?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            && let Some(delay) = delays.next()
        {
            tokio::time::sleep(*delay).await;
            continue;
        }
        return Ok(response);
    }
}

async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, AiError> {
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| AiError::TimeoutOrNetwork {
            message: Some(err.to_string()),
        })?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AiError::TimeoutOrNetwork {
                message: Some("Provider response exceeded size limit".to_string()),
            });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_bounded_error_text(response: reqwest::Response) -> String {
    match read_bounded_bytes(response, MAX_ERROR_BODY_BYTES).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => String::new(),
    }
}

impl Provider for ChatClient {
    async fn stream(
        &self,
        req: ChatRequest,
        mut on_delta: impl FnMut(&str) + Send,
    ) -> Result<Completion, AiError> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let body = self.build_request_body(&req);

        let mut response = send_retrying_unauthorized(|| {
            let mut builder = self
                .client
                .post(&url)
                .bearer_auth(&self.api_key)
                .json(&body);

            for (name, value) in &self.extra_headers {
                builder = builder.header(name, value);
            }
            builder
        })
        .await?;

        let status = response.status();
        if !status.is_success() {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let error_body = read_bounded_error_text(response).await;
            return Err(map_http_error(
                status.as_u16(),
                &error_body,
                retry_after.as_deref(),
            ));
        }

        let mut parser = SseParser::new(req.model);
        let mut last_data_at = Instant::now();

        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| AiError::TimeoutOrNetwork {
                message: Some(err.to_string()),
            })?
        {
            let feed_status = parser.feed(&chunk, &mut on_delta)?;
            if feed_status.saw_data {
                last_data_at = Instant::now();
            } else if last_data_at.elapsed() > DATA_IDLE_TIMEOUT {
                return Err(AiError::TimeoutOrNetwork {
                    message: Some("Timed out waiting for model tokens".to_string()),
                });
            }

            if feed_status.done {
                break;
            }
        }

        let completion = parser.finish(&mut on_delta)?;
        if !completion.complete {
            return Err(AiError::CutOff);
        }
        if completion.text.trim().is_empty() {
            return Err(AiError::EmptyResult);
        }

        Ok(completion)
    }
}

#[derive(Debug, Deserialize)]
struct OpenRouterKeyEnvelope {
    data: OpenRouterKeyData,
}

#[derive(Debug, Deserialize)]
struct OpenRouterKeyData {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    limit_remaining: Option<f64>,
    #[serde(default)]
    usage_daily: Option<f64>,
    #[serde(default)]
    usage_weekly: Option<f64>,
    #[serde(default)]
    usage_monthly: Option<f64>,
}

/// Verifies an OpenRouter API key via `GET /api/v1/key`.
/// Reports the key's label and `limit_remaining` (`None` = no limit on this key).
pub async fn test_openrouter_key(api_key: &str) -> Result<KeyTestResultDto, AiError> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err(AiError::NoKey);
    }

    let client = build_http_client()?;
    fetch_key_info(&client, OPENROUTER_BASE_URL, trimmed).await
}

async fn fetch_key_info(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<KeyTestResultDto, AiError> {
    let url = format!("{base_url}/key");
    let response = send_retrying_unauthorized(|| {
        client
            .get(&url)
            .bearer_auth(api_key)
            .header("X-OpenRouter-Title", "Redline")
    })
    .await?;

    let status = response.status();
    if !status.is_success() {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let body = read_bounded_error_text(response).await;
        return Err(map_http_error(
            status.as_u16(),
            &body,
            retry_after.as_deref(),
        ));
    }

    let body = read_bounded_bytes(response, MAX_KEY_BODY_BYTES).await?;
    let parsed: OpenRouterKeyEnvelope =
        serde_json::from_slice(&body).map_err(|err| AiError::TimeoutOrNetwork {
            message: Some(format!("Invalid key check response ({:?})", err.classify())),
        })?;

    Ok(KeyTestResultDto {
        label: parsed.data.label,
        limit_remaining: parsed.data.limit_remaining,
        usage_daily: parsed
            .data
            .usage_daily
            .filter(|v| v.is_finite() && *v >= 0.0),
        usage_weekly: parsed
            .data
            .usage_weekly
            .filter(|v| v.is_finite() && *v >= 0.0),
        usage_monthly: parsed
            .data
            .usage_monthly
            .filter(|v| v.is_finite() && *v >= 0.0),
    })
}

#[derive(Debug, Deserialize)]
struct ModelsListEnvelope {
    #[serde(default)]
    data: Vec<Value>,
}

/// Checks that a custom model ID exists in OpenRouter's catalog and derives its `ReasoningMode`.
/// Only the small derived result is stored in settings — never the full catalog.
pub async fn validate_custom_model(
    model_id: &str,
    api_key: Option<&str>,
) -> Result<ReasoningMode, AiError> {
    let target = model_id.trim();
    if target.is_empty() || target.len() > 128 || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AiError::BadRequest {
            message: Some("Model ID must be a valid non-empty identifier".to_string()),
        });
    }

    let client = build_http_client()?;
    let url = format!("{OPENROUTER_BASE_URL}/models");
    let response = send_retrying_unauthorized(|| {
        let mut req = client.get(&url).header("X-OpenRouter-Title", "Redline");
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }
        req
    })
    .await?;

    let status = response.status();
    if !status.is_success() {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let body = read_bounded_error_text(response).await;
        return Err(map_http_error(
            status.as_u16(),
            &body,
            retry_after.as_deref(),
        ));
    }

    let body = read_bounded_bytes(response, MAX_MODELS_BODY_BYTES).await?;
    let parsed: ModelsListEnvelope =
        serde_json::from_slice(&body).map_err(|err| AiError::TimeoutOrNetwork {
            message: Some(format!("Invalid catalog response ({:?})", err.classify())),
        })?;

    let found = parsed
        .data
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(target));

    let Some(model_obj) = found else {
        return Err(AiError::BadRequest {
            message: Some(format!("Model '{target}' was not found on OpenRouter.")),
        });
    };

    Ok(crate::ai::models::derive_reasoning_mode_from_catalog(
        model_obj.get("reasoning"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::models::{CURATED_MODELS, reasoning_mode_for_model};
    use crate::ai::prompts::{Action, build_prompt, postprocess_reply};
    use crate::settings::{KEY_REJECTED_AFTER_SECS, KeyHealth};

    #[test]
    fn request_builder_sets_reasoning_privacy_and_omits_temperature() {
        let client = ChatClient::openrouter("test-key".to_string(), true, false).expect("client");

        for (model, expected_reasoning) in [
            (
                "anthropic/claude-haiku-5.5",
                Some(json!({ "effort": "none" })),
            ),
            ("openai/gpt-6-luna", Some(json!({ "effort": "none" }))),
            (
                "deepseek/deepseek-v4.1-flash",
                Some(json!({ "effort": "none" })),
            ),
            (
                "google/gemini-2.5-flash-lite",
                Some(json!({ "enabled": false })),
            ),
            ("qwen/qwen3.7-flash", Some(json!({ "enabled": false }))),
        ] {
            let req = ChatRequest {
                model: model.to_string(),
                system: "sys".to_string(),
                user: "usr".to_string(),
                max_tokens: 1024,
                reasoning: reasoning_mode_for_model(model, None),
            };
            let body = client.build_request_body(&req);
            assert!(body.get("temperature").is_none());
            assert_eq!(body.get("stream"), Some(&json!(true)));
            assert_eq!(body.get("max_tokens"), Some(&json!(1024)));
            assert_eq!(body.get("reasoning"), expected_reasoning.as_ref());
            assert_eq!(
                body.get("provider"),
                Some(&json!({ "data_collection": "deny" }))
            );
        }
    }

    #[test]
    fn request_builder_handles_omit_lowest_effort_and_privacy_off() {
        let client = ChatClient::openrouter("test-key".to_string(), false, false).expect("client");

        let omit_req = ChatRequest {
            model: "custom/model".to_string(),
            system: "sys".to_string(),
            user: "usr".to_string(),
            max_tokens: 2048,
            reasoning: ReasoningMode::Omit,
        };
        let omit_body = client.build_request_body(&omit_req);
        assert!(omit_body.get("reasoning").is_none());
        assert!(omit_body.get("provider").is_none());

        let mandatory_req = ChatRequest {
            model: "custom/reasoning".to_string(),
            system: "sys".to_string(),
            user: "usr".to_string(),
            max_tokens: 2048,
            reasoning: ReasoningMode::LowestEffort("minimal".to_string()),
        };
        let mandatory_body = client.build_request_body(&mandatory_req);
        assert_eq!(
            mandatory_body.get("reasoning"),
            Some(&json!({ "effort": "minimal" }))
        );
    }

    #[test]
    fn request_builder_sets_zdr_provider_filter() {
        let req = ChatRequest {
            model: "anthropic/claude-haiku-5.5".to_string(),
            system: "sys".to_string(),
            user: "usr".to_string(),
            max_tokens: 1024,
            reasoning: ReasoningMode::EffortNone,
        };

        let both = ChatClient::openrouter("test-key".to_string(), true, true).expect("both");
        assert_eq!(
            both.build_request_body(&req).get("provider"),
            Some(&json!({ "data_collection": "deny", "zdr": true }))
        );

        let zdr_only =
            ChatClient::openrouter("test-key".to_string(), false, true).expect("zdr only");
        assert_eq!(
            zdr_only.build_request_body(&req).get("provider"),
            Some(&json!({ "zdr": true }))
        );
    }

    /// Serves `responses` in order on 127.0.0.1, one per connection, then stops.
    /// Returns the base URL and a handle yielding how many requests were answered.
    fn mock_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<usize>) {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        let base_url = format!("http://{}", listener.local_addr().expect("addr"));
        let handle = std::thread::spawn(move || {
            let mut served = 0;
            let mut idle_since = Instant::now();
            // Stops once no request has arrived for a while, so an extra retry is counted.
            while idle_since.elapsed() < Duration::from_millis(400) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).expect("blocking");
                // Reads the whole request, body included: closing a socket with unread data
                // can reset the connection on Windows before the client reads the response.
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                let mut request_len = None;
                while request_len.is_none_or(|len| request.len() < len) {
                    let n = stream.read(&mut buf).expect("read");
                    assert!(n > 0, "client closed the connection mid-request");
                    request.extend_from_slice(&buf[..n]);
                    if request_len.is_none()
                        && let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                        let body_len = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .map_or(0, |v| v.trim().parse::<usize>().expect("content-length"));
                        request_len = Some(end + 4 + body_len);
                    }
                }
                let response = responses.get(served).expect("unexpected extra request");
                stream.write_all(response.as_bytes()).expect("write");
                served += 1;
                idle_since = Instant::now();
            }
            served
        });
        (base_url, handle)
    }

    fn http_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    const UNAUTHORIZED_BODY: &str = r#"{"error":{"message":"User not found.","code":401}}"#;
    const KEY_OK_BODY: &str = r#"{"data":{"label":"sk-or-v1-abc...xyz","limit":null,"limit_remaining":null,"usage":1.5,"usage_daily":0.25,"usage_weekly":0.5,"usage_monthly":1.5,"is_free_tier":false}}"#;

    #[test]
    fn key_test_succeeds_when_openrouter_answers_401_before_accepting_the_key() {
        let (base_url, server) = mock_server(vec![
            http_response("401 Unauthorized", UNAUTHORIZED_BODY),
            http_response("401 Unauthorized", UNAUTHORIZED_BODY),
            http_response("200 OK", KEY_OK_BODY),
        ]);
        let client = reqwest::Client::new();

        let result = tauri::async_runtime::block_on(fetch_key_info(&client, &base_url, "test-key"));

        let info = result.expect("a 401 that clears on retry must not fail the key test");
        assert_eq!(info.label.as_deref(), Some("sk-or-v1-abc...xyz"));
        assert_eq!(info.usage_daily, Some(0.25));
        assert_eq!(server.join().expect("server"), 3);
    }

    #[test]
    fn key_test_reports_unauthorized_only_after_every_retry_is_401() {
        let (base_url, server) =
            mock_server(vec![
                http_response("401 Unauthorized", UNAUTHORIZED_BODY);
                1 + UNAUTHORIZED_RETRY_DELAYS.len()
            ]);
        let client = reqwest::Client::new();

        let err = tauri::async_runtime::block_on(fetch_key_info(&client, &base_url, "test-key"))
            .expect_err("persistent 401");

        assert_eq!(err.code(), "ai_unauthorized");
        assert_eq!(err.provider_message(), Some("User not found."));
        assert_eq!(server.join().expect("server"), 3);
    }

    #[test]
    fn key_test_never_reports_transient_statuses_as_unauthorized() {
        for (status, expected_code) in [
            ("408 Request Timeout", "ai_network"),
            ("429 Too Many Requests", "ai_rate_limited"),
            ("500 Internal Server Error", "ai_unexpected"),
            ("502 Bad Gateway", "ai_bad_gateway"),
            ("503 Service Unavailable", "ai_no_provider"),
        ] {
            let (base_url, server) = mock_server(vec![http_response(status, "{}")]);
            let client = reqwest::Client::new();

            let err =
                tauri::async_runtime::block_on(fetch_key_info(&client, &base_url, "test-key"))
                    .expect_err(status);

            assert_eq!(err.code(), expected_code, "status {status}");
            assert_eq!(server.join().expect("server"), 1, "status {status}");
        }
    }

    #[test]
    fn rewrite_stream_retries_a_401_before_any_token_is_streamed() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let (base_url, server) = mock_server(vec![
            http_response("401 Unauthorized", UNAUTHORIZED_BODY),
            http_response("200 OK", sse),
        ]);
        let client = ChatClient {
            client: reqwest::Client::new(),
            base_url,
            api_key: "test-key".to_string(),
            extra_headers: Vec::new(),
            extra_body: Map::new(),
        };
        let req = ChatRequest {
            model: "anthropic/claude-haiku-5.5".to_string(),
            system: "sys".to_string(),
            user: "usr".to_string(),
            max_tokens: 64,
            reasoning: ReasoningMode::Omit,
        };

        let mut streamed = String::new();
        let completion =
            tauri::async_runtime::block_on(client.stream(req, |delta| streamed.push_str(delta)))
                .expect("a 401 that clears on retry must not fail the rewrite");

        assert_eq!(completion.text, "Hi");
        assert_eq!(streamed, "Hi");
        assert_eq!(server.join().expect("server"), 2);
    }

    /// Runs `checks` key tests, each answered with 401 on every retry, recording each outcome in
    /// `health` at the given Unix second, and returns the reported error codes.
    fn persistent_401_key_tests(health: &mut KeyHealth, at_secs: &[u64]) -> Vec<&'static str> {
        let per_check = 1 + UNAUTHORIZED_RETRY_DELAYS.len();
        let (base_url, server) =
            mock_server(vec![
                http_response("401 Unauthorized", UNAUTHORIZED_BODY);
                per_check * at_secs.len()
            ]);
        let client = reqwest::Client::new();
        let codes = at_secs
            .iter()
            .map(|&now| {
                let result =
                    tauri::async_runtime::block_on(fetch_key_info(&client, &base_url, "test-key"));
                health
                    .record(result, now)
                    .expect_err("persistent 401")
                    .code()
            })
            .collect();
        assert_eq!(server.join().expect("server"), per_check * at_secs.len());
        codes
    }

    fn worked_key() -> KeyHealth {
        let (base_url, server) = mock_server(vec![http_response("200 OK", KEY_OK_BODY)]);
        let client = reqwest::Client::new();
        let mut health = KeyHealth::default();
        let result = tauri::async_runtime::block_on(fetch_key_info(&client, &base_url, "test-key"));
        health.record(result, 1_000).expect("key accepted");
        assert_eq!(server.join().expect("server"), 1);
        assert!(health.worked);
        health
    }

    #[test]
    fn persistent_401_for_a_key_that_never_worked_is_reported_as_unauthorized() {
        let mut health = KeyHealth::default();

        assert_eq!(
            persistent_401_key_tests(&mut health, &[1_000]),
            ["ai_unauthorized"]
        );
        assert_eq!(health, KeyHealth::default());
    }

    #[test]
    fn persistent_401_for_a_key_that_worked_is_reported_as_unverified() {
        let mut health = worked_key();

        assert_eq!(
            persistent_401_key_tests(&mut health, &[2_000]),
            ["ai_key_unverified"]
        );
        assert!(health.worked);
        assert_eq!(health.unauthorized_count, 1);
    }

    #[test]
    fn worked_key_is_no_longer_accepted_after_three_401s_over_five_minutes() {
        let mut health = worked_key();
        let start = 10_000;

        // Many 401s inside five minutes stay temporary, like a long OpenRouter burst.
        assert_eq!(
            persistent_401_key_tests(&mut health, &[start, start + 60, start + 120, start + 299]),
            ["ai_key_unverified"; 4]
        );
        // The first 401 at least five minutes after the first one, with three or more seen.
        assert_eq!(
            persistent_401_key_tests(&mut health, &[start + KEY_REJECTED_AFTER_SECS]),
            ["ai_unauthorized"]
        );
        assert_eq!(health, KeyHealth::default());
        // From then on the key is treated as never having worked.
        assert_eq!(
            persistent_401_key_tests(&mut health, &[start + 400]),
            ["ai_unauthorized"]
        );
    }

    #[test]
    fn worked_key_stays_unverified_with_fewer_than_three_401s_or_after_a_success() {
        let mut health = worked_key();

        // Two 401s an hour apart: too few to give up on the key.
        assert_eq!(
            persistent_401_key_tests(&mut health, &[10_000, 13_600]),
            ["ai_key_unverified"; 2]
        );
        // A success in between restarts the count.
        health.record(Ok(()), 13_700).expect("success");
        assert_eq!(
            persistent_401_key_tests(&mut health, &[13_800, 14_000, 20_000]),
            ["ai_key_unverified", "ai_key_unverified", "ai_unauthorized"]
        );
    }

    /// Opt-in live check (not run in CI):
    /// `OPENROUTER_API_KEY=... cargo test --manifest-path src-tauri/Cargo.toml -- --ignored --nocapture`
    /// Confirms every curated model streams, finishes with `stop`, and emits `reasoning_tokens == 0`.
    #[test]
    #[ignore = "requires OPENROUTER_API_KEY and network access"]
    fn live_curated_models_check() {
        let api_key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY must be set");
        let client = ChatClient::openrouter(api_key, true, false).expect("openrouter client");
        let built = build_prompt(
            &Action::FixGrammar,
            "Teh quick brown fox jumpd over the dog.",
        );

        tauri::async_runtime::block_on(async {
            for model in CURATED_MODELS {
                let req = ChatRequest {
                    model: model.id.to_string(),
                    system: built.system.clone(),
                    user: built.user.clone(),
                    max_tokens: built.max_tokens,
                    reasoning: model.reasoning.to_mode(),
                };
                let mut chunks = 0usize;
                let completion = client
                    .stream(req, |_| {
                        chunks += 1;
                    })
                    .await
                    .unwrap_or_else(|e| panic!("model {} failed: {e:?}", model.id));

                let cleaned = postprocess_reply(&completion.text, &built);
                println!(
                    "[OK] {} -> finish={} chunks={} reasoning_tokens={:?} cost={:?} out={:?}",
                    model.id,
                    completion.finish_reason,
                    chunks,
                    completion.reasoning_tokens,
                    completion.cost_usd,
                    cleaned
                );

                assert!(completion.complete, "model {} incomplete", model.id);
                assert_eq!(
                    completion.finish_reason, "stop",
                    "model {} finish_reason != stop",
                    model.id
                );
                assert_eq!(
                    completion.reasoning_tokens.unwrap_or(0),
                    0,
                    "model {} used reasoning tokens ({:?}); reasoning-off config needs adjustment",
                    model.id,
                    completion.reasoning_tokens
                );
                assert!(chunks > 0, "model {} produced zero deltas", model.id);
                assert!(
                    !cleaned.trim().is_empty(),
                    "model {} returned empty text",
                    model.id
                );
            }
        });
    }
}
