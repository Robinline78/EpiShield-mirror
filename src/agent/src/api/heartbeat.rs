//! "POST /agents/heartbeat"

use super::{ApiClient, ApiError};
use crate::host::HostInfo;

impl ApiClient {
    /// Tells the server that this machine is online, and describes it.
    pub async fn send_heartbeat(&self, agent_token: &str, host: &HostInfo) -> Result<(), ApiError> {
        self.post("/agents/heartbeat", Some(agent_token), host)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Result of "send_heartbeat" when the server answers with "status".
    async fn heartbeat_with(status: u16) -> Result<(), ApiError> {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/agents/heartbeat"))
            .and(header("Authorization", "Bearer agent-secret"))
            .and(body_json(json!({
                "hostname": "pc-01",
                "os": "Fedora Linux 43",
                "agent_version": "0.1.0",
            })))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&server)
            .await;
        let host = HostInfo {
            hostname: "pc-01".into(),
            os: Some("Fedora Linux 43".into()),
            agent_version: "0.1.0",
        };
        let client = ApiClient::new(&server.uri()).unwrap();
        client.send_heartbeat("agent-secret", &host).await
    }

    #[tokio::test]
    async fn heartbeat_follows_the_contract() {
        assert!(heartbeat_with(204).await.is_ok());
        assert!(matches!(
            heartbeat_with(401).await,
            Err(ApiError::Unauthorized)
        ));
    }
}
