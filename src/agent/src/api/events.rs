//! "POST /agents/events"

use super::{ApiClient, ApiError, read_body};
use crate::event::Event;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct EventsRequest<'a> {
    events: &'a [Event],
}

/// What the server did with a batch. None of its events must be sent again.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct EventsResponse {
    pub accepted: usize,
    /// Already received in a previous batch.
    pub duplicates: usize,
    /// Invalid events: they would be rejected again.
    pub rejected: Vec<RejectedEvent>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct RejectedEvent {
    /// Position in the batch, from 0.
    pub index: usize,
    pub error: String,
}

impl ApiClient {
    /// Sends a batch of events, oldest first. The server accepts 1 to 500
    /// events and 1 MiB per batch: the caller must respect these limits.
    /// Sending the same batch twice is safe, the server ignores duplicates.
    #[cfg_attr(not(test), expect(dead_code, reason = "used by the sender (#12)"))]
    pub async fn send_events(
        &self,
        agent_token: &str,
        events: &[Event],
    ) -> Result<EventsResponse, ApiError> {
        let request = EventsRequest { events };
        let response = self
            .post("/agents/events", Some(agent_token), &request)
            .await?;
        read_body(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Details, EventKind, UsbAction};
    use serde_json::json;
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Result of "send_events" when the server answers with "response".
    async fn send_with(response: ResponseTemplate) -> Result<EventsResponse, ApiError> {
        let events = [UsbAction::Plugged, UsbAction::Removed]
            .map(|action| Event::new(EventKind::Usb(action), Details::new()));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/agents/events"))
            .and(header("Authorization", "Bearer agent-secret"))
            .and(body_json(json!({ "events": events })))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let client = ApiClient::new(&server.uri()).unwrap();
        client.send_events("agent-secret", &events).await
    }

    #[tokio::test]
    async fn send_events_follows_the_contract() {
        let body = json!({
            "accepted": 1,
            "duplicates": 0,
            "rejected": [{ "index": 1, "error": "invalid action for probe" }],
        });

        let report = send_with(ResponseTemplate::new(200).set_body_json(body))
            .await
            .unwrap();
        assert_eq!(
            report,
            EventsResponse {
                accepted: 1,
                duplicates: 0,
                rejected: vec![RejectedEvent {
                    index: 1,
                    error: "invalid action for probe".into(),
                }],
            }
        );
    }

    #[tokio::test]
    async fn send_events_reports_errors() {
        assert!(matches!(
            send_with(ResponseTemplate::new(401)).await,
            Err(ApiError::Unauthorized)
        ));
        assert!(matches!(
            send_with(ResponseTemplate::new(200).set_body_string("<html>")).await,
            Err(ApiError::InvalidResponse)
        ));
    }
}
