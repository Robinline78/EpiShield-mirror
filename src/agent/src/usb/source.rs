//! Access to uevents, behind a trait so the probe can be tested
//! without a USB device.

use super::uevent::Uevent;

pub trait UeventSource {
    /// Waits for the next uevent. "None" once the source is closed.
    async fn next_uevent(&mut self) -> Option<Uevent>;
}
