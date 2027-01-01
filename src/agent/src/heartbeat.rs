//! Regular signal that shows this machine as online on the dashboard.

use crate::api::ApiClient;
use crate::host::HostInfo;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{MissedTickBehavior, interval};

/// Sends a heartbeat now, then every "period". Never ends: a missed
/// heartbeat is not sent again, the next one replaces it.
pub async fn run(client: Arc<ApiClient>, agent_token: String, period: Duration) {
    let mut clock = interval(period);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);

    // Only changes are logged, not the same line every 30 seconds.
    let mut last_result = None;
    loop {
        clock.tick().await;
        let result = beat(&client, &agent_token).await;
        if last_result.as_ref() != Some(&result) {
            match &result {
                Ok(()) => println!("Heartbeat: received by the server"),
                Err(e) => eprintln!("Heartbeat: {e}"),
            }
            last_result = Some(result);
        }
    }
}

async fn beat(client: &ApiClient, agent_token: &str) -> Result<(), String> {
    // Read each time: the hostname may change while the agent is running.
    let host = HostInfo::read().map_err(|e| format!("cannot read the hostname: {e}"))?;
    client
        .send_heartbeat(agent_token, &host)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{sleep, timeout};
    use wiremock::matchers::{body_json, header, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn continues_after_failures() {
        let server = MockServer::start().await;
        for (status, times) in [(503, 1), (401, 1), (204, u64::MAX)] {
            Mock::given(path("/api/v1/agents/heartbeat"))
                .and(header("Authorization", "Bearer agent-secret"))
                .and(body_json(HostInfo::read().unwrap()))
                .respond_with(ResponseTemplate::new(status))
                .up_to_n_times(times)
                .expect(1..)
                .mount(&server)
                .await;
        }

        let client = Arc::new(ApiClient::new(&server.uri()).unwrap());
        let period = Duration::from_millis(10);
        let task = tokio::spawn(run(client, "agent-secret".into(), period));

        let four_heartbeats = async {
            while server.received_requests().await.unwrap().len() < 4 {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(5), four_heartbeats)
            .await
            .expect("the heartbeat stopped");
        assert!(!task.is_finished());
        task.abort();
    }

    #[tokio::test]
    async fn unreachable_server_is_an_error_not_a_panic() {
        // Bind then release a port, so nothing listens on it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);

        let client = ApiClient::new(&url).unwrap();
        let error = beat(&client, "agent-secret").await.unwrap_err();
        assert!(error.contains("cannot reach the server"), "{error}");
    }
}
