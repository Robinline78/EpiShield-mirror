//! HTTP client for the server API (see docs/api/agent-serveur.md).

mod error;
mod events;
mod heartbeat;
mod pair;

pub use error::ApiError;
pub use events::{EventsResponse, RejectedEvent};

use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{Client, Response, StatusCode, redirect};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const API_PREFIX: &str = "/api/v1";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Body of every error response.
#[derive(Deserialize)]
struct ErrorBody {
    error: String,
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

    /// Sends "body" as JSON to "route", authenticated
    /// if "agent_token" is given. Any status other than 2xx is an error.
    async fn post(
        &self,
        route: &str,
        agent_token: Option<&str>,
        body: &impl Serialize,
    ) -> Result<Response, ApiError> {
        let mut request = self
            .http
            .post(format!("{}{route}", self.base_url))
            .json(body);
        if let Some(token) = agent_token {
            request = request.header(AUTHORIZATION, bearer(token)?);
        }
        let response = request.send().await.map_err(ApiError::Network)?;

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

/// A token that does not fit in a header (damaged file) cannot be valid:
/// same reaction as a 401, instead of a network error retried forever.
fn bearer(token: &str) -> Result<HeaderValue, ApiError> {
    let mut value =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| ApiError::Unauthorized)?;
    // Hidden from debug output.
    value.set_sensitive(true);
    Ok(value)
}

/// JSON body of a success response.
async fn read_body<T: DeserializeOwned>(response: Response) -> Result<T, ApiError> {
    response.json().await.map_err(|e| {
        if e.is_decode() {
            ApiError::InvalidResponse
        } else {
            ApiError::Network(e)
        }
    })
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
        client.post("/test", None, &json!({})).await.unwrap_err()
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
                .post("/agents/test", None, &json!({ "hostname": "pc-01" }))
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
        let error = client.post("/test", None, &json!({})).await.unwrap_err();
        assert!(matches!(error, ApiError::Network(e) if e.is_timeout()));
    }

    #[tokio::test]
    async fn unreachable_server_error_shows_the_cause() {
        // Bind then release a port, so nothing listens on it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);

        let client = ApiClient::new(&url).unwrap();
        let error = client.post("/test", None, &json!({})).await.unwrap_err();
        assert!(matches!(error, ApiError::Network(_)));
        assert!(error.to_string().contains("refused"), "{error}");
    }

    #[tokio::test]
    async fn token_that_does_not_fit_in_a_header_is_refused_without_a_request() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;

        let client = ApiClient::new(&server.uri()).unwrap();
        let result = client
            .post("/test", Some("damaged\ntoken"), &json!({}))
            .await;
        assert!(matches!(result, Err(ApiError::Unauthorized)));
    }
}
