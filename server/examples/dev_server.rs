//! Rookery with two fake Proxmox nodes and an empty database, for the browser tests.
//!
//! It prints one line of JSON with the addresses and the setup code. Then it reads
//! commands: `stop 0`, `resume 0`, `certificate 0`. It answers each with `ok`.

#[path = "../tests/support/mod.rs"]
mod support;

use std::io::BufRead;
use std::net::TcpListener;
use std::time::Duration;

use rookery::AppState;
use serde_json::json;
use support::fake_pve::{FakePve, SECRET};

#[tokio::main]
async fn main() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = support::config(dir.path());
    config.timing.poll = Duration::from_millis(300);
    // The fake nodes ignore the wake-up packet. It must not leave this computer.
    let state = AppState::open(config).await.unwrap();
    let listener = TcpListener::bind(state.config.listen).unwrap();
    let mut nodes = [FakePve::start().await, FakePve::start().await];
    let info = json!({
        "url": format!("https://{}", listener.local_addr().unwrap()),
        "code": state.auth.setup_code(),
        "token_secret": SECRET,
        "nodes": nodes.each_ref().map(|fake| json!({
            "host": format!("127.0.0.1:{}", fake.endpoint().port),
            "fingerprint": fake.fingerprint(),
        })),
    });
    tokio::spawn(rookery::serve(state, listener));
    println!("{info}");

    let (sender, mut commands) = tokio::sync::mpsc::channel(1);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.blocking_send(line).is_err() {
                break;
            }
        }
    });
    while let Some(line) = commands.recv().await {
        let (command, index) = line.split_once(' ').expect("command and node");
        let fake = &mut nodes[index.parse::<usize>().unwrap()];
        match command {
            "stop" => fake.stop(),
            "resume" => fake.resume().await,
            "certificate" => {
                fake.stop();
                fake.change_certificate();
                fake.resume().await;
            }
            _ => panic!("unknown command: {command}"),
        }
        println!("ok");
    }
}
