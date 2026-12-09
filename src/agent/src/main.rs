mod heartbeat;

use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() {
    // The heartbeat runs in its own task.
    let mut hb = tokio::spawn(heartbeat::run(Duration::from_secs(30)));

    // Rajouter detection USB

    let mut sigterm = signal(SignalKind::terminate()).expect("Failed to listen for SIGTERM");

    tokio::select! {
        _ = tokio::signal::ctrl_c() => println!("Ctrl+C received, agent stopped"),
        _ = sigterm.recv() => println!("SIGTERM received, agent stopped"),
        res = &mut hb => {
            eprintln!("Heartbeat stopped unexpectedly: {res:?}");
            std::process::exit(1);
        }
    }

    hb.abort();
}
