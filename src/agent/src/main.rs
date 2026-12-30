mod api;
mod config;
// Not used yet: the probes (#9, #10) and the sender (#12) will build and send events.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the probes and the sender")
)]
mod event;
mod fim;
mod heartbeat;
mod host;
mod pairing;
// Not started yet: wired in main once the sender is complete (#12).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "started in main at the end of #12")
)]
mod sender;
mod token_store;
mod usb;

use api::ApiClient;
use event::Event;
use host::HostInfo;
use std::time::Duration;
use token_store::TokenStore;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinHandle};

/// Room for bursts of events (e.g. a whole directory copied at once).
const EVENT_QUEUE_SIZE: usize = 1024;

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
        Ok(client) => client,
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
    // Will authenticate the heartbeat (#13) and the events (#12).
    let _agent_token = match paired {
        Ok(token) => token,
        Err(e) => {
            eprintln!("Pairing: {e}");
            std::process::exit(1);
        }
    };

    // The heartbeat runs in its own task.
    let mut hb = tokio::spawn(heartbeat::run(Duration::from_secs(30)));

    // The probes send their events here.
    let (events_tx, mut events_rx) = mpsc::channel::<Event>(EVENT_QUEUE_SIZE);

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

    // Only the probes hold a sender: the channel closes if they all stop.
    drop(events_tx);

    // Until the sender (#12) exists, events are printed as JSON.
    let printer = tokio::spawn(async move {
        while let Some(event) = events_rx.recv().await {
            match serde_json::to_string(&event) {
                Ok(json) => println!("event: {json}"),
                Err(e) => eprintln!("cannot serialize event: {e}"),
            }
        }
    });

    tokio::select! {
        _ = sigint.recv() => println!("Ctrl+C received, agent stopped"),
        _ = sigterm.recv() => println!("SIGTERM received, agent stopped"),
        res = &mut hb => {
            eprintln!("Heartbeat stopped unexpectedly: {res:?}");
            std::process::exit(1);
        }
        res = wait_for(&mut fim) => {
            eprintln!("FIM probe stopped unexpectedly: {res:?}");
            std::process::exit(1);
        }
        res = &mut usb => {
            eprintln!("USB probe stopped unexpectedly: {res:?}");
            std::process::exit(1);
        }
    }

    hb.abort();
    if let Some(fim) = fim {
        fim.abort();
    }
    usb.abort();
    printer.abort();
}
