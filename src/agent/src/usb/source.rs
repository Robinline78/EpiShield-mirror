//! Access to uevents, behind a trait so the probe can be tested
//! without a USB device.

use super::uevent::Uevent;

pub trait UeventSource {
    /// Waits for the next uevent. "None" once the source is closed.
    async fn next_uevent(&mut self) -> Option<Uevent>;
}

/// Replays queued uevents, then closes.
#[cfg(test)]
#[derive(Default)]
pub struct MockSource {
    pub uevents: std::collections::VecDeque<Uevent>,
}

#[cfg(test)]
impl UeventSource for MockSource {
    async fn next_uevent(&mut self) -> Option<Uevent> {
        self.uevents.pop_front()
    }
}
