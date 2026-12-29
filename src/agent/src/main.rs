mod config;
// Not used yet: the probes (#9, #10) and the sender (#12) will build and send events.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the probes and the sender")
)]
mod event;
// Not started yet: wired in main once the probe is complete (#9).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "started in main at the end of #9")
)]
mod fim;
mod heartbeat;

use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() {
    let config = match config::Config::from_env(".env") {
        Ok(config) => config,
        Err(e) => {
            eprintln!("Invalid configuration: {e}");
            std::process::exit(1);
        }
    };
    // Never print the token itself, only whether it is set.
    println!(
        "Agent starting: server={}, proc={}, state={}, pairing_token={}, watch={:?} (recursive={})",
        config.server_url,
        config.proc_path.display(),
        config.state_dir.display(),
        if config.pairing_token.is_some() {
            "set"
        } else {
            "unset"
        },
        config.watch_paths,
        config.watch_recursive,
    );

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
