mod api;
mod config;
// Some kinds of events are not reported by any probe yet.
#[cfg_attr(not(test), expect(dead_code, reason = "used by the next probes"))]
mod event;
mod fim;
mod heartbeat;
mod host;
mod pairing;
mod sender;
mod token_store;
mod usb;

use api::ApiClient;
use event::Event;
use host::HostInfo;
use std::sync::Arc;
use std::time::Duration;
use token_store::TokenStore;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinHandle};
use tokio::time::timeout;

/// The server shows a machine as offline after 90 s without a heartbeat.
const HEARTBEAT_PERIOD: Duration = Duration::from_secs(30);
/// Room for bursts of events (e.g. a whole directory copied at once).
const EVENT_QUEUE_SIZE: usize = 1024;
/// Time left to send the last events when the agent stops. Shorter than the
/// 10 s Docker waits before killing a container.
const LAST_EVENTS_TIMEOUT: Duration = Duration::from_secs(5);

/// Waits for an optional task: never completes if the task was not started.
async fn wait_for(task: &mut Option<JoinHandle<()>>) -> Result<(), JoinError> {
    match task {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

#[tokio::main]
async fn main() {
    // Registered first: a signal received during startup is not lost.
    let mut sigint = signal(SignalKind::interrupt()).expect("Failed to listen for SIGINT");
    let mut sigterm = signal(SignalKind::terminate()).expect("Failed to listen for SIGTERM");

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

    if config.server_url.starts_with("http://") {
        eprintln!("Warning: the server URL uses http, tokens are sent in clear (development only)");
    }

    let client = match ApiClient::new(&config.server_url) {
        Ok(client) => Arc::new(client),
        Err(e) => {
            eprintln!("Cannot create the HTTP client: {e}");
            std::process::exit(1);
        }
    };
    let host = match HostInfo::read() {
        Ok(host) => host,
        Err(e) => {
            eprintln!("Cannot read the hostname: {e}");
            std::process::exit(1);
        }
    };
    let store = TokenStore::new(&config.state_dir);

    // May wait for the server: stays interruptible.
    let paired = tokio::select! {
        res = pairing::load_or_pair(&client, &store, config.pairing_token.as_deref(), &host) => res,
        _ = sigint.recv() => return println!("Ctrl+C received, agent stopped"),
        _ = sigterm.recv() => return println!("SIGTERM received, agent stopped"),
    };
    let agent_token = match paired {
        Ok(token) => token,
        Err(e) => {
            eprintln!("Pairing: {e}");
            std::process::exit(1);
        }
    };

    // The heartbeat runs in its own task.
    let mut hb = tokio::spawn(heartbeat::run(
        client.clone(),
        agent_token.clone(),
        HEARTBEAT_PERIOD,
    ));

    // The probes send their events here.
    let (events_tx, events_rx) = mpsc::channel::<Event>(EVENT_QUEUE_SIZE);
    let mut sender = sender::spawn(client, agent_token, events_rx);

    let mut fim = match fim::spawn(
        &config.watch_paths,
        config.watch_recursive,
        events_tx.clone(),
    ) {
        Ok(task) => task,
        Err(e) => {
            eprintln!("FIM: cannot start inotify: {e}");
            std::process::exit(1);
        }
    };

    let mut usb = match usb::spawn(&config.proc_path, events_tx.clone()) {
        Ok(task) => task,
        Err(e) => {
            eprintln!("USB: cannot listen for uevents: {e}");
            std::process::exit(1);
        }
    };

    // Only the probes can send events: the channel closes when they all stop.
    drop(events_tx);

    let failure = tokio::select! {
        _ = sigint.recv() => { println!("Ctrl+C received, stopping"); None }
        _ = sigterm.recv() => { println!("SIGTERM received, stopping"); None }
        res = &mut hb => Some(("Heartbeat", res)),
        res = wait_for(&mut fim) => Some(("FIM probe", res)),
        res = &mut usb => Some(("USB probe", res)),
        res = &mut sender => Some(("Event sender", res)),
    };
    if let Some((task, res)) = &failure {
        eprintln!("{task} stopped unexpectedly: {res:?}");
    }

    // Without the probes, the sender ends as soon as everything is sent.
    hb.abort();
    if let Some(fim) = fim {
        fim.abort();
    }
    usb.abort();
    if !sender.is_finished() && timeout(LAST_EVENTS_TIMEOUT, sender).await.is_err() {
        eprintln!("Events: the last ones could not be sent and are lost");
    }

    println!("Agent stopped");
    if failure.is_some() {
        std::process::exit(1);
    }
}
