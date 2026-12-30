//! HTTP client for the server API (see docs/api/agent-serveur.md).

use crate::host::HostInfo;
use reqwest::{Client, Response, StatusCode, redirect};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use std::time::Duration;
use uuid::Uuid;

const API_PREFIX: &str = "/api/v1";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// One variant per reaction expected from the agent by the API contract.
#[derive(Debug)]
pub enum ApiError {
    /// 400: sending the same request again would fail the same way.
    BadRequest(String),
    /// 401: token refused or agent revoked.
    Unauthorized,
    /// 413: request body too large.
    TooLarge,
    /// 5xx: server unavailable, retry later.
    Server(StatusCode),
    /// Any status the contract does not define.
    Unexpected(StatusCode),
    /// Success status, but a body that does not follow the contract.
    InvalidResponse,
    /// No response: connection refused, DNS, TLS, timeout...
    Network(reqwest::Error),
}

impl ApiError {
    /// True if the same request may succeed later.
    pub fn is_transient(&self) -> bool {
        matches!(self, ApiError::Server(_) | ApiError::Network(_))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::BadRequest(message) => write!(f, "request refused by the server: {message}"),
            ApiError::Unauthorized => write!(f, "token refused by the server"),
            ApiError::TooLarge => write!(f, "request body too large for the server"),
            ApiError::Server(status) => write!(f, "server unavailable ({status})"),
            ApiError::Unexpected(status) => {
                write!(f, "unexpected response from the server ({status})")
            }
            ApiError::InvalidResponse => write!(f, "invalid response body from the server"),
            ApiError::Network(e) => {
                // reqwest hides the actual cause (e.g. "connection refused") in its sources.
                write!(f, "cannot reach the server: {e}")?;
                let mut source = e.source();
                while let Some(cause) = source {
                    write!(f, ": {cause}")?;
                    source = cause.source();
                }
                Ok(())
            }
        }
    }
}

impl Error for ApiError {}

/// Body of every error response.
#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

#[derive(Serialize)]
struct PairRequest<'a> {
    pairing_token: &'a str,
    #[serde(flatten)]
    host: &'a HostInfo,
}

/// No "Debug": the token must not end up in the logs.
#[derive(Deserialize)]
pub struct PairResponse {
    pub agent_id: Uuid,
    /// Sent only once by the server.
    pub agent_token: String,
}

pub struct ApiClient {
    http: Client,
    base_url: String,
}

impl ApiClient {
    pub fn new(server_url: &str) -> Result<Self, ApiError> {
        Self::with_timeout(server_url, REQUEST_TIMEOUT)
    }

    fn with_timeout(server_url: &str, timeout: Duration) -> Result<Self, ApiError> {
        let http = Client::builder()
            .timeout(timeout)
            .user_agent(concat!("epishield-agent/", env!("CARGO_PKG_VERSION")))
            // The API never redirects: do not send tokens to another host.
            .redirect(redirect::Policy::none())
            .build()
            .map_err(ApiError::Network)?;

        Ok(ApiClient {
            http,
            base_url: format!("{}{API_PREFIX}", server_url.trim_end_matches('/')),
        })
    }

    /// Exchanges a single-use pairing token for an agent token.
    pub async fn pair(
        &self,
        pairing_token: &str,
        host: &HostInfo,
    ) -> Result<PairResponse, ApiError> {
        let request = PairRequest {
            pairing_token,
            host,
        };
        let response = self.post("/agents/pair", &request).await?;

        match response.json::<PairResponse>().await {
            Ok(paired) if !paired.agent_token.trim().is_empty() => Ok(paired),
            Ok(_) => Err(ApiError::InvalidResponse),
            Err(e) if e.is_decode() => Err(ApiError::InvalidResponse),
            Err(e) => Err(ApiError::Network(e)),
        }
    }

    /// Sends "body" as JSON to "route" (e.g. "/agents/pair").
    /// Any status other than 2xx is an error.
    async fn post(&self, route: &str, body: &impl Serialize) -> Result<Response, ApiError> {
        let response = self
            .http
            .post(format!("{}{route}", self.base_url))
            .json(body)
            .send()
            .await
            .map_err(ApiError::Network)?;

        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::BAD_REQUEST => Err(ApiError::BadRequest(error_message(response).await)),
            StatusCode::UNAUTHORIZED => Err(ApiError::Unauthorized),
            StatusCode::PAYLOAD_TOO_LARGE => Err(ApiError::TooLarge),
            status if status.is_server_error() => Err(ApiError::Server(status)),
            status => Err(ApiError::Unexpected(status)),
        }
    }
}

/// Message of an error response, only meant for the logs.
async fn error_message(response: Response) -> String {
    match response.json::<ErrorBody>().await {
        Ok(body) => body.error,
        Err(_) => "no details".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Error returned when the server answers with "response".
    async fn error_for(response: ResponseTemplate) -> ApiError {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(response)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();
        client.post("/test", &json!({})).await.unwrap_err()
    }

    #[tokio::test]
    async fn posts_json_under_the_api_prefix() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/agents/test"))
            .and(body_json(json!({ "hostname": "pc-01" })))
            .respond_with(ResponseTemplate::new(201))
            .expect(2)
            .mount(&server)
            .await;

        // A trailing slash in the configured URL must not change the path.
        for url in [server.uri(), format!("{}/", server.uri())] {
            let client = ApiClient::new(&url).unwrap();
            let response = client
                .post("/agents/test", &json!({ "hostname": "pc-01" }))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
        }
    }

    #[tokio::test]
    async fn statuses_are_mapped_to_the_contract_errors() {
        let bad_request =
            ResponseTemplate::new(400).set_body_json(json!({ "error": "missing hostname" }));
        assert!(matches!(
            error_for(bad_request).await,
            ApiError::BadRequest(message) if message == "missing hostname"
        ));
        assert!(matches!(
            error_for(ResponseTemplate::new(400).set_body_string("<html>")).await,
            ApiError::BadRequest(message) if message == "no details"
        ));
        assert!(matches!(
            error_for(ResponseTemplate::new(401)).await,
            ApiError::Unauthorized
        ));
        assert!(matches!(
            error_for(ResponseTemplate::new(413)).await,
            ApiError::TooLarge
        ));
        assert!(matches!(
            error_for(ResponseTemplate::new(503)).await,
            ApiError::Server(StatusCode::SERVICE_UNAVAILABLE)
        ));
        assert!(matches!(
            error_for(ResponseTemplate::new(404)).await,
            ApiError::Unexpected(StatusCode::NOT_FOUND)
        ));
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let other_host = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&other_host)
            .await;

        let redirect =
            ResponseTemplate::new(307).insert_header("Location", other_host.uri().as_str());
        assert!(matches!(
            error_for(redirect).await,
            ApiError::Unexpected(StatusCode::TEMPORARY_REDIRECT)
        ));
    }

    #[tokio::test]
    async fn slow_server_is_a_network_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;

        let client = ApiClient::with_timeout(&server.uri(), Duration::from_millis(100)).unwrap();
        let error = client.post("/test", &json!({})).await.unwrap_err();
        assert!(matches!(error, ApiError::Network(e) if e.is_timeout()));
    }

    #[tokio::test]
    async fn unreachable_server_error_shows_the_cause() {
        // Bind then release a port, so nothing listens on it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);

        let client = ApiClient::new(&url).unwrap();
        let error = client.post("/test", &json!({})).await.unwrap_err();
        assert!(matches!(error, ApiError::Network(_)));
        assert!(error.to_string().contains("refused"), "{error}");
    }

    fn host() -> HostInfo {
        HostInfo {
            hostname: "pc-01".into(),
            os: Some("Fedora Linux 43".into()),
            agent_version: "0.1.0",
        }
    }

    /// Result of "pair" when the server answers with "response".
    async fn pair_with(response: ResponseTemplate) -> Result<PairResponse, ApiError> {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/agents/pair"))
            .and(body_json(json!({
                "pairing_token": "one-time",
                "hostname": "pc-01",
                "os": "Fedora Linux 43",
                "agent_version": "0.1.0",
            })))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();
        client.pair("one-time", &host()).await
    }

    #[tokio::test]
    async fn pair_follows_the_contract() {
        let id = "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11";
        // Unknown fields must be ignored.
        let body = json!({ "agent_id": id, "agent_token": "secret", "new_field": 1 });

        let paired = pair_with(ResponseTemplate::new(201).set_body_json(body))
            .await
            .ok()
            .unwrap();
        assert_eq!(paired.agent_id.to_string(), id);
        assert_eq!(paired.agent_token, "secret");
    }

    #[tokio::test]
    async fn pair_rejects_a_body_without_a_usable_token() {
        let id = "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11";
        for body in [
            json!({ "agent_id": id }),
            json!({ "agent_id": id, "agent_token": "" }),
            json!("not an object"),
        ] {
            let result = pair_with(ResponseTemplate::new(201).set_body_json(&body)).await;
            assert!(matches!(result, Err(ApiError::InvalidResponse)), "{body}");
        }
    }
}
