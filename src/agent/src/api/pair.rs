//! "POST /agents/pair"

use super::{ApiClient, ApiError, read_body};
use crate::host::HostInfo;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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

impl ApiClient {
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
        let response = self.post("/agents/pair", None, &request).await?;

        let paired: PairResponse = read_body(response).await?;
        if paired.agent_token.trim().is_empty() {
            return Err(ApiError::InvalidResponse);
        }
        Ok(paired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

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

    #[tokio::test]
    async fn pairing_does_not_send_an_agent_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;

        let client = ApiClient::new(&server.uri()).unwrap();
        assert!(client.pair("one-time", &host()).await.is_err());
        let requests = server.received_requests().await.unwrap();
        assert!(!requests[0].headers.contains_key("Authorization"));
    }
}
