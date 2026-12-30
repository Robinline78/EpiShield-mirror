//! Pairing: exchanges the pairing token given by the administrator
//! for the agent token used by every other request (ADR-0013).

use crate::api::{ApiClient, ApiError};
use crate::host::HostInfo;
use crate::token_store::TokenStore;
use std::error::Error;
use std::{fmt, io};
use uuid::Uuid;

#[derive(Debug)]
pub enum PairingError {
    /// The agent token could not be saved. Detected before calling the server.
    NotWritable(io::Error),
    /// 401: the server does not say if the token is unknown, expired or used.
    Refused,
    Api(ApiError),
    /// Paired, but the agent token is lost.
    NotSaved(io::Error),
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PairingError::NotWritable(e) => write!(
                f,
                "cannot write the agent token, the pairing token was not used: {e}"
            ),
            PairingError::Refused => write!(
                f,
                "pairing token invalid, expired or already used: generate a new one on the server"
            ),
            PairingError::Api(e) => write!(f, "{e}"),
            PairingError::NotSaved(e) => write!(
                f,
                "paired, but the agent token could not be saved: {e}. \
                 Generate a new pairing token on the server"
            ),
        }
    }
}

impl Error for PairingError {}

pub struct PairedAgent {
    pub id: Uuid,
    pub token: String,
}

/// Pairs this machine and saves its agent token, replacing any previous one.
/// On failure, the previous token is kept.
pub async fn pair(
    client: &ApiClient,
    store: &TokenStore,
    pairing_token: &str,
    host: &HostInfo,
) -> Result<PairedAgent, PairingError> {
    // The pairing token works only once: do not waste it.
    store.check_writable().map_err(PairingError::NotWritable)?;

    let paired = client
        .pair(pairing_token, host)
        .await
        .map_err(|e| match e {
            ApiError::Unauthorized => PairingError::Refused,
            e => PairingError::Api(e),
        })?;

    // The server never sends this token again: save it before anything else.
    store
        .save(&paired.agent_token)
        .map_err(PairingError::NotSaved)?;
    Ok(PairedAgent {
        id: paired.agent_id,
        token: paired.agent_token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    const AGENT_ID: &str = "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11";

    /// Pairs with a server that answers "response", and must be called "calls" times.
    async fn pair_with(
        state_dir: &Path,
        response: ResponseTemplate,
        calls: u64,
    ) -> Result<PairedAgent, PairingError> {
        let server = MockServer::start().await;
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(response)
            .expect(calls)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();
        let host = HostInfo {
            hostname: "pc-01".into(),
            os: None,
            agent_version: "0.1.0",
        };
        pair(&client, &TokenStore::new(state_dir), "one-time", &host).await
    }

    fn success() -> ResponseTemplate {
        ResponseTemplate::new(201)
            .set_body_json(json!({ "agent_id": AGENT_ID, "agent_token": "new" }))
    }

    #[tokio::test]
    async fn agent_token_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        store.save("old").unwrap();

        let agent = pair_with(dir.path(), success(), 1).await.ok().unwrap();

        assert_eq!(agent.id.to_string(), AGENT_ID);
        assert_eq!(agent.token, "new");
        assert_eq!(store.load().unwrap().as_deref(), Some("new"));
    }

    #[tokio::test]
    async fn refused_token_has_a_clear_message_and_keeps_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        store.save("old").unwrap();

        let error = pair_with(dir.path(), ResponseTemplate::new(401), 1)
            .await
            .err()
            .unwrap();

        assert!(matches!(error, PairingError::Refused));
        assert!(error.to_string().contains("generate a new one"), "{error}");
        assert_eq!(store.load().unwrap().as_deref(), Some("old"));
    }

    #[tokio::test]
    async fn server_error_is_not_reported_as_a_bad_token() {
        let dir = tempfile::tempdir().unwrap();
        let result = pair_with(dir.path(), ResponseTemplate::new(500), 1).await;
        assert!(matches!(
            result,
            Err(PairingError::Api(ApiError::Server(_)))
        ));
        assert_eq!(TokenStore::new(dir.path()).load().unwrap(), None);
    }

    #[tokio::test]
    async fn pairing_token_is_not_used_when_the_state_dir_is_unusable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();

        // 0 calls expected: checked when the mock server is dropped.
        let result = pair_with(&file.join("state"), success(), 0).await;
        assert!(matches!(result, Err(PairingError::NotWritable(_))));
    }
}
