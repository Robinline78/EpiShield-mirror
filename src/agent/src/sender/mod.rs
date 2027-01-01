//! Sends the events of the probes to the server.

mod delivery;
mod queue;

use crate::agent_token::AgentToken;
use crate::api::ApiClient;
use crate::event::Event;
use delivery::EventSender;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Starts sending "events" to the server in its own task. It ends once the
/// probes are stopped and every event is sent.
pub fn spawn(
    client: Arc<ApiClient>,
    agent_token: Arc<AgentToken>,
    events: mpsc::Receiver<Event>,
) -> JoinHandle<()> {
    tokio::spawn(EventSender::new(client, agent_token, events).run())
}
