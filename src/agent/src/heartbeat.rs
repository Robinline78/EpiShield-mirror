//! Regular signal that shows this machine as online on the dashboard.

use crate::agent_token::AgentToken;
use crate::api::{ApiClient, ApiError};
use crate::host::HostInfo;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

#[derive(Clone, Copy)]
struct Periods {
    /// The server shows a machine as offline after 90 s without a heartbeat.
    normal: Duration,
    /// While the token is refused: only the administrator can solve it.
    refused: Duration,
}

const PERIODS: Periods = Periods {
    normal: Duration::from_secs(30),
    refused: Duration::from_secs(5 * 60),
};

/// Sends a heartbeat now, then every 30 seconds. Never ends: a missed
/// heartbeat is not sent again, the next one replaces it.
pub async fn run(client: Arc<ApiClient>, token: Arc<AgentToken>) {
    run_every(PERIODS, client, token).await
}

async fn run_every(periods: Periods, client: Arc<ApiClient>, token: Arc<AgentToken>) {
    // Only changes are logged, not the same line every 30 seconds.
    let mut last_result = None;
    loop {
        let start = Instant::now();
        let result = beat(&client, &token).await;
        if last_result.as_ref() != Some(&result) {
            match &result {
                Ok(()) => println!("Heartbeat: received by the server"),
                Err(e) => eprintln!("Heartbeat: {e}"),
            }
            last_result = Some(result);
        }

        let period = if token.is_refused() {
            periods.refused
        } else {
            periods.normal
        };
        // From the start: a slow server does not delay the next heartbeat.
        sleep_until(start + period).await;
    }
}

/// Sends one heartbeat. Its answer tells if the token is accepted.
async fn beat(client: &ApiClient, token: &AgentToken) -> Result<(), String> {
    // Read each time: the hostname may change while the agent is running.
    let host = HostInfo::read().map_err(|e| format!("cannot read the hostname: {e}"))?;
    let result = client.send_heartbeat(token.secret(), &host).await;
    match &result {
        Ok(()) => token.mark_accepted(),
        Err(ApiError::Unauthorized) => token.mark_refused(),
        // Says nothing about the token.
        Err(_) => {}
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{sleep, timeout};
    use wiremock::matchers::{body_json, header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const SHORT: Duration = Duration::from_millis(10);
    const NEVER: Duration = Duration::from_secs(3600);

    /// Fake server that gives each status once, then the last one forever.
    async fn server(statuses: &[u16]) -> MockServer {
        let server = MockServer::start().await;
        for (i, status) in statuses.iter().enumerate() {
            let mock = Mock::given(path("/api/v1/agents/heartbeat"))
                .and(header("Authorization", "Bearer agent-secret"))
                .and(body_json(HostInfo::read().unwrap()))
                .respond_with(ResponseTemplate::new(*status));
            let mock = if i + 1 < statuses.len() {
                mock.up_to_n_times(1)
            } else {
                mock
            };
            mock.mount(&server).await;
        }
        server
    }

    fn token() -> Arc<AgentToken> {
        Arc::new(AgentToken::new("agent-secret".into()))
    }

    /// Runs the heartbeat until the server has received "count" of them.
    async fn run_until(
        server: &MockServer,
        token: &Arc<AgentToken>,
        periods: Periods,
        count: usize,
    ) {
        let client = Arc::new(ApiClient::new(&server.uri()).unwrap());
        let received = async {
            while server.received_requests().await.unwrap().len() < count {
                sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::select! {
            () = run_every(periods, client, token.clone()) => unreachable!("never ends"),
            result = timeout(Duration::from_secs(5), received) => {
                result.expect("heartbeats missing");
            }
        }
    }

    #[tokio::test]
    async fn continues_after_server_errors() {
        let server = server(&[503, 400, 204]).await;
        let token = token();
        let periods = Periods {
            normal: SHORT,
            refused: NEVER,
        };
        run_until(&server, &token, periods, 5).await;
        assert!(!token.is_refused());
    }

    #[tokio::test]
    async fn slows_down_while_the_token_is_refused() {
        let server = server(&[204, 401]).await;
        let token = token();
        let client = Arc::new(ApiClient::new(&server.uri()).unwrap());
        let periods = Periods {
            normal: SHORT,
            refused: NEVER,
        };

        let run = run_every(periods, client, token.clone());
        assert!(timeout(Duration::from_millis(300), run).await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
        assert!(token.is_refused());
    }

    #[tokio::test]
    async fn token_accepted_again_restores_the_normal_rhythm() {
        // The 503 does not mean that the token is accepted.
        let server = server(&[401, 503, 204]).await;
        let token = token();
        let periods = Periods {
            normal: SHORT,
            refused: SHORT,
        };
        run_until(&server, &token, periods, 4).await;
        assert!(!token.is_refused());
    }

    #[tokio::test]
    async fn error_unrelated_to_the_token_does_not_change_its_status() {
        // Bind then release a port, so nothing listens on it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let client = ApiClient::new(&url).unwrap();
        let token = token();

        let error = beat(&client, &token).await.unwrap_err();
        assert!(error.contains("cannot reach the server"), "{error}");
        assert!(!token.is_refused());

        token.mark_refused();
        beat(&client, &token).await.unwrap_err();
        assert!(token.is_refused());
    }
}
