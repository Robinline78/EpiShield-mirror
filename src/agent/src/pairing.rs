//! Pairing: exchanges the pairing token given by the administrator
//! for the agent token used by every other request (ADR-0013).

use crate::api::{ApiClient, ApiError};
use crate::host::HostInfo;
use crate::token_store::TokenStore;
use std::error::Error;
use std::time::Duration;
use std::{fmt, io};

const FIRST_RETRY_DELAY: Duration = Duration::from_secs(2);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum PairingError {
    /// The saved agent token exists but cannot be read.
    Unreadable(io::Error),
    /// Not paired yet, and no pairing token is configured.
    NoToken,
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
            PairingError::Unreadable(e) => write!(f, "cannot read the agent token: {e}"),
            PairingError::NoToken => write!(
                f,
                "this machine is not paired: generate a pairing token on the server \
                 and set EPISHIELD_PAIRING_TOKEN"
            ),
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

/// Agent token of this machine: the saved one, or a new one obtained with
/// "pairing_token" on the first start. Waits for the server if it is
/// unavailable. Once paired, the pairing token is only used if the server
/// refuses the saved one.
pub async fn load_or_pair(
    client: &ApiClient,
    store: &TokenStore,
    pairing_token: Option<&str>,
    host: &HostInfo,
) -> Result<String, PairingError> {
    if let Some(token) = store.load().map_err(PairingError::Unreadable)? {
        return Ok(match pairing_token {
            Some(pairing_token) => keep_or_replace(client, store, token, pairing_token, host).await,
            None => {
                println!("Pairing: agent token found, already paired");
                token
            }
        });
    }
    let pairing_token = pairing_token.ok_or(PairingError::NoToken)?;
    pair_with_retry(client, store, pairing_token, host, FIRST_RETRY_DELAY).await
}

/// Pairs again if the server refuses the saved token, for instance after the
/// machine was revoked. Tried only once, and never fails: this machine must
/// stay monitored, and the saved token may be accepted again later.
async fn keep_or_replace(
    client: &ApiClient,
    store: &TokenStore,
    saved: String,
    pairing_token: &str,
    host: &HostInfo,
) -> String {
    match client.send_heartbeat(&saved, host).await {
        Ok(()) => {
            println!("Pairing: already paired, the pairing token is ignored");
            return saved;
        }
        Err(ApiError::Unauthorized) => {
            println!("Pairing: saved agent token refused by the server, pairing again");
        }
        Err(e) => {
            eprintln!("Pairing: saved agent token kept without checking it: {e}");
            return saved;
        }
    }

    match pair(client, store, pairing_token, host).await {
        Ok(token) => token,
        Err(e) => {
            eprintln!("Pairing: {e}. The saved agent token is kept");
            saved
        }
    }
}

/// Only retries when the server is unavailable: a refused token stays refused.
async fn pair_with_retry(
    client: &ApiClient,
    store: &TokenStore,
    pairing_token: &str,
    host: &HostInfo,
    mut delay: Duration,
) -> Result<String, PairingError> {
    loop {
        match pair(client, store, pairing_token, host).await {
            Err(PairingError::Api(e)) if e.is_transient() => {
                eprintln!("Pairing: {e}, new attempt in {} s", delay.as_secs());
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(MAX_RETRY_DELAY);
            }
            result => return result,
        }
    }
}

/// Pairs this machine and saves its agent token, replacing any previous one.
/// On failure, the previous token is kept.
async fn pair(
    client: &ApiClient,
    store: &TokenStore,
    pairing_token: &str,
    host: &HostInfo,
) -> Result<String, PairingError> {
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
    println!("Pairing: paired as agent {}", paired.agent_id);
    Ok(paired.agent_token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use wiremock::matchers::{header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const AGENT_ID: &str = "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11";

    /// Pairs with a server that answers "response", and must be called "calls" times.
    async fn pair_with(
        state_dir: &Path,
        response: ResponseTemplate,
        calls: u64,
    ) -> Result<String, PairingError> {
        let server = MockServer::start().await;
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(response)
            .expect(calls)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();
        pair(&client, &TokenStore::new(state_dir), "one-time", &host()).await
    }

    fn host() -> HostInfo {
        HostInfo {
            hostname: "pc-01".into(),
            os: None,
            agent_version: "0.1.0",
        }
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

        let token = pair_with(dir.path(), success(), 1).await.unwrap();

        assert_eq!(token, "new");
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

    #[tokio::test]
    async fn saved_token_is_used_without_calling_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        store.save("saved").unwrap();
        let server = MockServer::start().await;
        let client = ApiClient::new(&server.uri()).unwrap();

        let token = load_or_pair(&client, &store, None, &host()).await.unwrap();
        assert_eq!(token, "saved");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    /// Starts with a saved token and a pairing token. "heartbeat" is the
    /// answer to the saved token, "pair" the answer to the pairing token if
    /// it must be used. Checks that the token returned is also the one saved.
    async fn start_again(heartbeat: u16, pair: Option<ResponseTemplate>) -> String {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        store.save("saved").unwrap();

        let server = MockServer::start().await;
        Mock::given(path("/api/v1/agents/heartbeat"))
            .and(header("Authorization", "Bearer saved"))
            .respond_with(ResponseTemplate::new(heartbeat))
            .expect(1)
            .mount(&server)
            .await;
        let pair_calls = u64::from(pair.is_some());
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(pair.unwrap_or_else(success))
            .expect(pair_calls)
            .mount(&server)
            .await;

        let client = ApiClient::new(&server.uri()).unwrap();
        let token = load_or_pair(&client, &store, Some("one-time"), &host())
            .await
            .unwrap();
        assert_eq!(store.load().unwrap(), Some(token.clone()));
        token
    }

    #[tokio::test]
    async fn refused_saved_token_is_replaced() {
        assert_eq!(start_again(401, Some(success())).await, "new");
    }

    #[tokio::test]
    async fn saved_token_is_kept_if_pairing_again_fails() {
        // Tried only once, even if the server is unavailable.
        for status in [401, 503] {
            let pair = ResponseTemplate::new(status);
            assert_eq!(start_again(401, Some(pair)).await, "saved");
        }
    }

    #[tokio::test]
    async fn pairing_token_is_not_used_unless_the_saved_one_is_refused() {
        for heartbeat in [204, 503] {
            assert_eq!(start_again(heartbeat, None).await, "saved");
        }
    }

    #[tokio::test]
    async fn first_start_without_pairing_token_explains_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        let client = ApiClient::new("http://localhost:1").unwrap();

        let error = load_or_pair(&client, &store, None, &host())
            .await
            .unwrap_err();
        assert!(matches!(error, PairingError::NoToken));
        assert!(error.to_string().contains("EPISHIELD_PAIRING_TOKEN"));
    }

    #[tokio::test]
    async fn retries_until_the_server_is_available() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        let server = MockServer::start().await;
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(success())
            .expect(1)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();

        let delay = Duration::from_millis(1);
        let token = pair_with_retry(&client, &store, "one-time", &host(), delay)
            .await
            .unwrap();
        assert_eq!(token, "new");
    }

    #[tokio::test]
    async fn refused_token_is_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let store = TokenStore::new(dir.path());
        let server = MockServer::start().await;
        Mock::given(path("/api/v1/agents/pair"))
            .respond_with(ResponseTemplate::new(401))
            .expect(1)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();

        let result = load_or_pair(&client, &store, Some("one-time"), &host()).await;
        assert!(matches!(result, Err(PairingError::Refused)));
    }
}
