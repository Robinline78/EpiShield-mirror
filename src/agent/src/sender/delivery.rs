//! Sending loop: one batch at a time, sent again until the server has it.

use super::queue::EventQueue;
use crate::agent_token::AgentToken;
use crate::api::{ApiClient, ApiError, EventsResponse, RejectedEvent};
use crate::event::Event;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

#[derive(Clone, Copy)]
struct Delays {
    /// Doubled after each failure in a row, up to "max_retry".
    first_retry: Duration,
    max_retry: Duration,
    /// Lost events are reported this often while the token is refused,
    /// which may last for days.
    loss_report: Duration,
}

const DELAYS: Delays = Delays {
    first_retry: Duration::from_secs(2),
    max_retry: Duration::from_secs(60),
    loss_report: Duration::from_secs(5 * 60),
};

pub struct EventSender {
    client: Arc<ApiClient>,
    agent_token: Arc<AgentToken>,
    inbox: Inbox,
    /// Batches to send before those of the queue, the next one at the end.
    unsent: Vec<Vec<Event>>,
    delays: Delays,
    retry_delay: Duration,
    /// The last attempt failed: tells when to report that it works again.
    failing: bool,
}

impl EventSender {
    pub fn new(
        client: Arc<ApiClient>,
        agent_token: Arc<AgentToken>,
        events: mpsc::Receiver<Event>,
    ) -> Self {
        Self::with_delays(client, agent_token, events, DELAYS)
    }

    fn with_delays(
        client: Arc<ApiClient>,
        agent_token: Arc<AgentToken>,
        events: mpsc::Receiver<Event>,
        delays: Delays,
    ) -> Self {
        EventSender {
            client,
            agent_token,
            inbox: Inbox {
                events,
                queue: EventQueue::new(),
                lost: 0,
            },
            unsent: Vec::new(),
            delays,
            retry_delay: delays.first_retry,
            failing: false,
        }
    }

    /// Runs until the probes are stopped and every event is sent.
    pub async fn run(mut self) {
        while let Some(batch) = self.next_batch().await {
            self.wait_for_token().await;
            let request = self.client.send_events(self.agent_token.secret(), &batch);
            let result = self.inbox.receive_during(request).await;

            if let Some(delay) = self.settle(batch, result) {
                self.inbox.receive_during(sleep(delay)).await;
            }
            self.inbox.report_lost();
        }
    }

    /// Sends nothing while the token is refused: the heartbeat keeps asking
    /// the server, and wakes the sender up once it is accepted.
    async fn wait_for_token(&mut self) {
        while self.agent_token.is_refused() {
            let accepted = timeout(self.delays.loss_report, self.agent_token.accepted());
            let _ = self.inbox.receive_during(accepted).await;
            self.inbox.report_lost();
        }
    }

    /// Waits for something to send. "None" once there will be nothing more.
    async fn next_batch(&mut self) -> Option<Vec<Event>> {
        if let Some(batch) = self.unsent.pop() {
            return Some(batch);
        }
        self.inbox.next_batch().await
    }

    /// Decides what happens to a batch after an attempt. Returns the time to
    /// wait before the next one.
    fn settle(
        &mut self,
        mut batch: Vec<Event>,
        result: Result<EventsResponse, ApiError>,
    ) -> Option<Duration> {
        match result {
            Ok(response) => {
                report_rejected(&batch, &response.rejected);
                if self.failing {
                    println!("Events: received by the server again");
                }
                self.failing = false;
                self.retry_delay = self.delays.first_retry;
                None
            }
            Err(ApiError::TooLarge) if batch.len() > 1 => {
                let second_half = batch.split_off(batch.len() / 2);
                self.unsent.push(second_half);
                self.unsent.push(batch);
                None
            }
            // Would fail the same way again, and block the next events.
            Err(e @ (ApiError::TooLarge | ApiError::BadRequest(_))) => {
                eprintln!("Events: {e}, {} event(s) dropped", batch.len());
                None
            }
            Err(ApiError::Unauthorized) => {
                self.agent_token.mark_refused();
                self.unsent.push(batch);
                self.failing = true;
                None
            }
            // The server may have stored the batch even without a valid
            // response: it ignores the events it already has.
            Err(e) => {
                let delay = self.retry_delay;
                eprintln!("Events: {e}, new attempt in {} s", delay.as_secs());
                self.unsent.push(batch);
                self.failing = true;
                self.retry_delay = (delay * 2).min(self.delays.max_retry);
                Some(delay)
            }
        }
    }
}

/// Moves the events from the channel to the queue. The channel must never
/// stay full: the probes would be blocked.
struct Inbox {
    events: mpsc::Receiver<Event>,
    queue: EventQueue,
    /// Events lost since the last report.
    lost: usize,
}

impl Inbox {
    /// Oldest events, waiting for one if there is none.
    /// "None" once the queue is empty and the probes are stopped.
    async fn next_batch(&mut self) -> Option<Vec<Event>> {
        // A loop, because an event too big is not queued.
        while self.queue.is_empty() {
            let event = self.events.recv().await?;
            self.push(event);
            // Send together the events that arrived together.
            while let Ok(event) = self.events.try_recv() {
                self.push(event);
            }
            // If they are all lost, the next event may be hours away.
            self.report_lost();
        }
        Some(self.queue.next_batch())
    }

    /// Runs "work" to its end while still receiving events.
    async fn receive_during<T>(&mut self, work: impl Future<Output = T>) -> T {
        let mut work = pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return result,
                // Disabled once the channel is closed.
                Some(event) = self.events.recv() => self.push(event),
            }
        }
    }

    fn push(&mut self, event: Event) {
        self.lost += self.queue.push(event);
    }

    /// Not at each loss: a full queue loses one event for each new one.
    fn report_lost(&mut self) {
        if self.lost > 0 {
            eprintln!(
                "Events: {} event(s) lost, queue full or event too big",
                self.lost
            );
            self.lost = 0;
        }
    }
}

fn report_rejected(batch: &[Event], rejected: &[RejectedEvent]) {
    for RejectedEvent { index, error } in rejected {
        match batch.get(*index) {
            Some(event) => eprintln!(
                "Events: {:?} event {} rejected by the server: {error}",
                event.kind, event.id
            ),
            None => eprintln!("Events: event rejected by the server: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Details, EventKind, UsbAction};
    use reqwest::StatusCode;
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use uuid::Uuid;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    const SHORT_DELAYS: Delays = Delays {
        first_retry: Duration::from_millis(10),
        max_retry: Duration::from_millis(40),
        loss_report: Duration::from_millis(50),
    };

    fn event() -> Event {
        Event::new(EventKind::Usb(UsbAction::Plugged), Details::new())
    }

    fn accepted() -> ResponseTemplate {
        ResponseTemplate::new(200)
            .set_body_json(json!({ "accepted": 1, "duplicates": 0, "rejected": [] }))
    }

    fn ids(events: &[Event]) -> Vec<Uuid> {
        events.iter().map(|event| event.id).collect()
    }

    /// Fake server: "answer" gets the number of the request, from 0, and the
    /// number of events of the batch.
    async fn server(
        answer: impl Fn(usize, usize) -> ResponseTemplate + Send + Sync + 'static,
    ) -> MockServer {
        let server = MockServer::start().await;
        let calls = Mutex::new(0);
        Mock::given(method("POST"))
            .and(path("/api/v1/agents/events"))
            .and(header("Authorization", "Bearer agent-secret"))
            .respond_with(move |request: &Request| {
                let mut calls = calls.lock().unwrap();
                *calls += 1;
                answer(*calls - 1, batch_ids(request).len())
            })
            .mount(&server)
            .await;
        server
    }

    fn batch_ids(request: &Request) -> Vec<Uuid> {
        let body: Value = request.body_json().unwrap();
        let events = body["events"].as_array().unwrap();
        events
            .iter()
            .map(|event| event["id"].as_str().unwrap().parse().unwrap())
            .collect()
    }

    /// Batches received by the server, in order.
    async fn received(server: &MockServer) -> Vec<Vec<Uuid>> {
        let requests = server.received_requests().await.unwrap();
        requests.iter().map(batch_ids).collect()
    }

    fn sender(url: &str, events: mpsc::Receiver<Event>) -> EventSender {
        let client = Arc::new(ApiClient::new(url).unwrap());
        EventSender::with_delays(client, token(), events, SHORT_DELAYS)
    }

    fn token() -> Arc<AgentToken> {
        Arc::new(AgentToken::new("agent-secret".into()))
    }

    /// Sends "events", then stops the probes and waits for the sender.
    async fn send_all(server: &MockServer, events: &[Event]) {
        let (tx, rx) = mpsc::channel(events.len());
        for event in events {
            tx.send(event.clone()).await.unwrap();
        }
        drop(tx);
        timeout(Duration::from_secs(5), sender(&server.uri(), rx).run())
            .await
            .expect("the sender did not stop");
    }

    #[tokio::test]
    async fn events_that_arrive_together_are_sent_in_one_batch() {
        let server = server(|_, _| accepted()).await;
        let events = [event(), event(), event()];
        let (tx, rx) = mpsc::channel(3);
        for event in &events {
            tx.send(event.clone()).await.unwrap();
        }
        drop(tx);

        let client = Arc::new(ApiClient::new(&server.uri()).unwrap());
        EventSender::new(client, token(), rx).run().await;
        assert_eq!(received(&server).await, [ids(&events)]);
    }

    #[tokio::test]
    async fn same_batch_is_sent_again_until_the_server_accepts_it() {
        let server = server(|call, _| match call {
            0 => ResponseTemplate::new(503),
            // A 200 that does not come from our server.
            1 => ResponseTemplate::new(200).set_body_string("<html>"),
            _ => accepted(),
        })
        .await;
        let events = [event(), event()];
        send_all(&server, &events).await;
        assert_eq!(received(&server).await, vec![ids(&events); 3]);
    }

    #[tokio::test]
    async fn nothing_is_sent_while_the_token_is_refused() {
        let server = server(|call, _| match call {
            0 => ResponseTemplate::new(401),
            _ => accepted(),
        })
        .await;
        let (tx, rx) = mpsc::channel(1);
        let sender = sender(&server.uri(), rx);
        let token = sender.agent_token.clone();
        let task = tokio::spawn(sender.run());

        let first = event();
        tx.send(first.clone()).await.unwrap();
        timeout(Duration::from_secs(5), async {
            while !token.is_refused() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the 401 was ignored");

        // The probes continue, longer than every delay of the sender.
        let others = [event(), event(), event()];
        for event in &others {
            tx.send(event.clone()).await.unwrap();
        }
        drop(tx);
        sleep(Duration::from_millis(150)).await;
        assert_eq!(received(&server).await.len(), 1);

        token.mark_accepted();
        timeout(Duration::from_secs(5), task)
            .await
            .expect("the sender did not start again")
            .unwrap();
        let first = vec![first.id];
        assert_eq!(
            received(&server).await,
            [first.clone(), first, ids(&others)]
        );
    }

    #[tokio::test]
    async fn events_received_during_a_failure_are_sent_after_it() {
        let server = server(|call, _| match call {
            0 => ResponseTemplate::new(503).set_delay(Duration::from_millis(100)),
            _ => accepted(),
        })
        .await;
        // Room for one event: the probes would block without the queue.
        let (tx, rx) = mpsc::channel(1);
        let task = tokio::spawn(sender(&server.uri(), rx).run());

        let first = event();
        tx.send(first.clone()).await.unwrap();
        while server.received_requests().await.unwrap().is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
        let others = [event(), event(), event()];
        for event in &others {
            tx.send(event.clone()).await.unwrap();
        }
        drop(tx);
        timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();

        let first = vec![first.id];
        assert_eq!(
            received(&server).await,
            [first.clone(), first, ids(&others)]
        );
    }

    #[tokio::test]
    async fn batch_too_large_is_split_and_stays_in_order() {
        let server = server(|_, events| match events {
            0..=2 => accepted(),
            _ => ResponseTemplate::new(413),
        })
        .await;
        let events: Vec<Event> = (0..5).map(|_| event()).collect();
        send_all(&server, &events).await;

        let sizes: Vec<usize> = received(&server).await.iter().map(Vec::len).collect();
        assert_eq!(sizes, [5, 2, 3, 1, 2]);
        let delivered: Vec<Uuid> = received(&server)
            .await
            .into_iter()
            .filter(|batch| batch.len() <= 2)
            .flatten()
            .collect();
        assert_eq!(delivered, ids(&events));
    }

    #[tokio::test]
    async fn refused_batches_do_not_block_the_next_ones() {
        let (_tx, rx) = mpsc::channel(1);
        let mut sender = sender("http://localhost", rx);

        // Too large even alone, or invalid as a whole.
        assert_eq!(sender.settle(vec![event()], Err(ApiError::TooLarge)), None);
        let invalid = Err(ApiError::BadRequest("invalid JSON".into()));
        assert_eq!(sender.settle(vec![event(), event()], invalid), None);
        // An event rejected inside an accepted batch, with a wrong index too.
        let rejected = [0, 9].map(|index| RejectedEvent {
            index,
            error: "invalid".into(),
        });
        let response = EventsResponse {
            accepted: 0,
            duplicates: 0,
            rejected: rejected.into(),
        };
        assert_eq!(sender.settle(vec![event()], Ok(response)), None);
        assert!(sender.unsent.is_empty());
    }

    #[tokio::test]
    async fn lost_event_is_reported_without_waiting_for_another_one() {
        let (tx, rx) = mpsc::channel(1);
        let mut inbox = sender("http://localhost", rx).inbox;
        let mut too_big = event();
        let name = "x".repeat(2 * 1024 * 1024);
        too_big.details.insert("name".into(), name.into());
        tx.send(too_big).await.unwrap();

        // Still waiting for an event to send, but the loss is reported.
        let waiting = timeout(Duration::from_millis(100), inbox.next_batch()).await;
        assert!(waiting.is_err());
        assert_eq!(inbox.lost, 0);
        assert!(inbox.queue.is_empty());
    }

    #[tokio::test]
    async fn retry_delay_grows_up_to_its_maximum_then_starts_again() {
        let (_tx, rx) = mpsc::channel(1);
        let mut sender = sender("http://localhost", rx);
        let fail = |sender: &mut EventSender, error| {
            let delay = sender.settle(vec![event()], Err(error));
            assert_eq!(sender.unsent.pop().unwrap().len(), 1);
            delay.unwrap().as_millis()
        };
        let unavailable = || ApiError::Server(StatusCode::SERVICE_UNAVAILABLE);

        let delays: Vec<u128> = (0..4).map(|_| fail(&mut sender, unavailable())).collect();
        assert_eq!(delays, [10, 20, 40, 40]);

        let response = EventsResponse {
            accepted: 1,
            duplicates: 0,
            rejected: Vec::new(),
        };
        assert_eq!(sender.settle(vec![event()], Ok(response)), None);
        assert_eq!(fail(&mut sender, unavailable()), 10);
    }
}
