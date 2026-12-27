//! Rookery with two fake Proxmox nodes and an empty database, for the browser tests.
//!
//! It prints one line of JSON with the addresses and the setup code. Then it reads
//! commands and answers each with `ok`. The number is the node:
//! `stop 0`, `resume 0`, `certificate 0`, `cpu 0 0.5`, `hang 0 /journal`,
//! `refuse 0 /journal`, `answer 0 /tasks []`. Paths without a node are of that node.

#[path = "../tests/support/mod.rs"]
mod support;

use std::io::BufRead;
use std::net::TcpListener;
use std::time::Duration;

use rookery::AppState;
use serde_json::{Value, json};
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
        let mut words = line.splitn(4, ' ');
        let mut word = || words.next().unwrap_or_default();
        let (command, index, value, data) = (word(), word(), word(), word());
        let fake = &mut nodes[index.parse::<usize>().expect("the node")];
        let path = match value {
            "/version" => value.to_owned(),
            _ => format!("/nodes/node-a{value}"),
        };
        match command {
            "stop" => fake.stop(),
            "resume" => fake.resume().await,
            "certificate" => {
                fake.stop();
                fake.change_certificate();
                fake.resume().await;
            }
            "cpu" => {
                let text = include_str!("../tests/fixtures/pve/node-status.json");
                let mut status: Value = serde_json::from_str(text).unwrap();
                status["cpu"] = json!(value.parse::<f64>().unwrap());
                fake.respond("GET", "/nodes/node-a/status", 200, status);
            }
            "hang" => {
                let never = Duration::from_secs(3600);
                fake.respond_after(never, "GET", &path, 200, Value::Null);
            }
            "refuse" => fake.respond("GET", &path, 403, json!("Permission check failed")),
            "answer" => {
                let data = serde_json::from_str(data).expect("JSON after the path");
                fake.respond("GET", &path, 200, data);
            }
            _ => panic!("unknown command: {command}"),
        }
        println!("ok");
    }
}
