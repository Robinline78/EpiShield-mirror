use chrono::Utc;
use std::time::Duration;
use tokio::time::{MissedTickBehavior, interval};

/// Heartbeat loop : always on.
pub async fn run(period: Duration) {
    let mut clock = interval(period);
    clock.set_missed_tick_behavior(MissedTickBehavior::Delay);

    let mut seq: u64 = 0;
    loop {
        clock.tick().await;
        seq += 1;
        send(seq).await;
    }
}

async fn send(seq: u64) {
    let now = Utc::now();
    println!("heartbeat #{seq} à {}", now.to_rfc3339());
    // TODO : send the heartbeat to the backend
}
