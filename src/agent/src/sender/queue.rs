//! Events waiting to be sent, in memory: they are lost if the agent stops.

use crate::event::Event;
use std::collections::VecDeque;

/// Limits of the API contract for one batch.
const MAX_BATCH_EVENTS: usize = 500;
const MAX_BATCH_BYTES: usize = 1024 * 1024;
/// JSON around the events of a batch.
const ENVELOPE_BYTES: usize = r#"{"events":[]}"#.len();

/// About 50,000 file events, which take 4 times more in memory (65 MB).
/// Beyond that, the server has been unavailable for long: the agent must not
/// take all the memory of the machine.
const MAX_QUEUE_BYTES: usize = 16 * 1024 * 1024;

pub struct EventQueue {
    /// Oldest first.
    events: VecDeque<QueuedEvent>,
    /// Sum of the sizes of "events".
    bytes: usize,
    max_bytes: usize,
}

struct QueuedEvent {
    event: Event,
    /// Size in a batch: JSON of the event and its separator.
    bytes: usize,
}

impl EventQueue {
    pub fn new() -> Self {
        Self::with_max_bytes(MAX_QUEUE_BYTES)
    }

    fn with_max_bytes(max_bytes: usize) -> Self {
        EventQueue {
            events: VecDeque::new(),
            bytes: 0,
            max_bytes,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Adds an event. If the queue is full, the oldest events are dropped to
    /// make room. Returns the number of events lost, to be reported.
    pub fn push(&mut self, event: Event) -> usize {
        // Too big for any batch: it would block the queue forever.
        let Some(bytes) =
            batch_size(&event).filter(|bytes| ENVELOPE_BYTES + bytes <= MAX_BATCH_BYTES)
        else {
            return 1;
        };

        self.events.push_back(QueuedEvent { event, bytes });
        self.bytes += bytes;

        let mut lost = 0;
        while self.bytes > self.max_bytes && self.pop().is_some() {
            lost += 1;
        }
        lost
    }

    /// Takes the oldest events, as many as one batch accepts.
    /// Empty only if the queue is empty.
    pub fn next_batch(&mut self) -> Vec<Event> {
        let mut batch = Vec::new();
        let mut batch_bytes = ENVELOPE_BYTES;

        while batch.len() < MAX_BATCH_EVENTS
            && let Some(next) = self.events.front()
            && batch_bytes + next.bytes <= MAX_BATCH_BYTES
        {
            batch_bytes += next.bytes;
            batch.extend(self.pop());
        }
        batch
    }

    fn pop(&mut self) -> Option<Event> {
        let oldest = self.events.pop_front()?;
        self.bytes -= oldest.bytes;
        Some(oldest.event)
    }
}

/// "None" if the event cannot be written in JSON.
fn batch_size(event: &Event) -> Option<usize> {
    Some(serde_json::to_vec(event).ok()?.len() + ",".len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Details, EventKind, FileAction};
    use serde_json::json;
    use uuid::Uuid;

    /// Event whose "details" hold a text of "length" bytes.
    fn event(length: usize) -> Event {
        let details = Details::from_iter([("path".into(), "x".repeat(length).into())]);
        Event::new(EventKind::File(FileAction::Created), details)
    }

    /// Queues "count" events and returns their ids.
    fn fill(queue: &mut EventQueue, count: usize, length: usize) -> Vec<Uuid> {
        (0..count)
            .map(|_| {
                let event = event(length);
                let id = event.id;
                assert_eq!(queue.push(event), 0);
                id
            })
            .collect()
    }

    fn ids(events: &[Event]) -> Vec<Uuid> {
        events.iter().map(|event| event.id).collect()
    }

    #[test]
    fn batches_keep_the_order_and_the_maximum_number_of_events() {
        let mut queue = EventQueue::new();
        let expected = fill(&mut queue, MAX_BATCH_EVENTS + 1, 10);

        assert_eq!(ids(&queue.next_batch()), expected[..MAX_BATCH_EVENTS]);
        assert_eq!(ids(&queue.next_batch()), expected[MAX_BATCH_EVENTS..]);
        assert!(queue.is_empty() && queue.next_batch().is_empty());
        assert_eq!(queue.bytes, 0);
    }

    #[test]
    fn batches_do_not_exceed_the_maximum_body_size() {
        let mut queue = EventQueue::new();
        let expected = fill(&mut queue, 100, 16 * 1024);

        let batch = queue.next_batch();
        let body = serde_json::to_vec(&json!({ "events": batch })).unwrap();
        assert!(body.len() <= MAX_BATCH_BYTES, "{} bytes", body.len());
        // One more event would not have fit.
        assert!(body.len() + 17 * 1024 > MAX_BATCH_BYTES);

        let rest = queue.next_batch();
        assert_eq!([ids(&batch), ids(&rest)].concat(), expected);
    }

    #[test]
    fn full_queue_drops_the_oldest_events() {
        let size = batch_size(&event(100)).unwrap();
        // The size of an event varies by a few bytes with its date.
        let mut queue = EventQueue::with_max_bytes(3 * size + size / 2);
        let expected = fill(&mut queue, 3, 100);

        let last = event(100);
        let last_id = last.id;
        assert_eq!(queue.push(last), 1);
        assert_eq!(
            ids(&queue.next_batch()),
            [expected[1], expected[2], last_id]
        );
    }

    #[test]
    fn event_too_big_for_a_batch_is_dropped_alone() {
        let mut queue = EventQueue::new();
        let expected = fill(&mut queue, 1, 10);

        assert_eq!(queue.push(event(MAX_BATCH_BYTES)), 1);
        assert_eq!(ids(&queue.next_batch()), expected);
    }
}
