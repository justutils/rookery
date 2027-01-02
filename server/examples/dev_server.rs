//! Rookery with two fake Proxmox nodes and an empty database, for the browser tests.
//!
//! It prints one line of JSON with the addresses and the setup code. Then it reads
//! commands and answers each with `ok`. The number is the node:
//! `stop 0`, `resume 0`, `certificate 0`, `cpu 0 0.5`, `version 0 9.2.4`, `hang 0 /journal`,
//! `refuse 0 /journal`, `answer 0 /tasks []`,
//! `accept 0 /lxc/102/status/start UPID:...` for a POST. Paths are of the node,
//! except those with two slashes, such as `//access/permissions`.

#[path = "../tests/support/mod.rs"]
mod support;

use std::io::BufRead;
use std::net::TcpListener;
use std::time::Duration;

use rookery::AppState;
use serde_json::{Value, json};
use support::fake_console::Tmux;
use support::fake_pve::{FakePve, SECRET};

/// The samples end at a fixed moment. The page shows them better when it is now.
fn recent(text: &str) -> Value {
    let mut rows: Value = serde_json::from_str(text).unwrap();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    let shift = (now - 1_800_000_000) / 60 * 60;
    for row in rows.as_array_mut().unwrap() {
        for name in ["time", "starttime", "endtime"] {
            if let Some(time) = row.get(name).and_then(Value::as_i64) {
                row[name] = json!(time + shift);
            }
        }
    }
    rows
}

#[tokio::main]
async fn main() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = support::config(dir.path());
    config.timing.poll = Duration::from_millis(300);
    config.timing.keep_alive = Duration::from_secs(2);
    config.timing.follow = Duration::from_millis(100);
    // The fake nodes ignore the wake-up packet. It must not leave this computer.
    let state = AppState::open(config).await.unwrap();
    let listener = TcpListener::bind(state.config.listen).unwrap();
    let api = TcpListener::bind(state.config.listen).unwrap();
    let mut nodes = [FakePve::start().await, FakePve::start().await];
    for fake in &nodes {
        for (path, text) in [
            (
                "rrddata",
                include_str!("../tests/fixtures/pve/rrddata-hour.json"),
            ),
            ("tasks", include_str!("../tests/fixtures/pve/tasks.json")),
        ] {
            fake.respond("GET", &format!("/nodes/node-a/{path}"), 200, recent(text));
        }
    }
    let info = json!({
        "url": format!("https://{}", listener.local_addr().unwrap()),
        "code": state.auth.setup_code(),
        "token_secret": SECRET,
        "nodes": nodes.each_ref().map(|fake| json!({
            "host": format!("127.0.0.1:{}", fake.endpoint().port),
            "fingerprint": fake.fingerprint(),
        })),
    });
    tokio::spawn(rookery::serve(state, listener, Some(api)));
    println!("{info}");

    let (sender, mut commands) = tokio::sync::mpsc::channel(1);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let status = include_str!("../tests/fixtures/pve/node-status.json");
    let mut statuses: [Value; 2] = [(); 2].map(|()| serde_json::from_str(status).unwrap());
    while let Some(line) = commands.recv().await {
        let mut words = line.splitn(4, ' ');
        let mut word = || words.next().unwrap_or_default();
        let (command, index, value, data) = (word(), word(), word(), word());
        let fake = &mut nodes[index.parse::<usize>().expect("the node")];
        let path = match value.strip_prefix("//") {
            Some(path) => format!("/{path}"),
            None => format!("/nodes/node-a{value}"),
        };
        match command {
            "stop" => fake.stop(),
            "resume" => fake.resume().await,
            "certificate" => {
                fake.stop();
                fake.change_certificate();
                fake.resume().await;
            }
            "cpu" | "version" => {
                let status = &mut statuses[index.parse::<usize>().unwrap()];
                match command {
                    "cpu" => status["cpu"] = json!(value.parse::<f64>().unwrap()),
                    _ => {
                        status["pveversion"] = json!(format!("pve-manager/{value}/x"));
                        let version = json!({ "version": value, "release": "9", "repoid": "x" });
                        fake.respond("GET", "/version", 200, version);
                    }
                }
                fake.respond("GET", "/nodes/node-a/status", 200, status.clone());
            }
            "hang" => {
                let never = Duration::from_secs(3600);
                fake.respond_after(never, "GET", &path, 200, Value::Null);
            }
            "refuse" => fake.respond("GET", &path, 403, json!("Permission check failed")),
            "accept" => fake.respond("POST", &path, 200, json!(data)),
            "accept_delete" => fake.respond("DELETE", &path, 200, json!(data)),
            "accept_put" => fake.respond("PUT", &path, 200, json!(data)),
            "refuse_post" => {
                let reason = data;
                fake.respond("POST", &path, 500, json!(reason));
            }
            // `root 0 password`, or `root 0 password {"totp":true} code`.
            "root" => fake.set_root(value, data.split_once(' ')),
            // What only root gets: `as_root 0 /apt/update []`, `root_post 0 /apt/update UPID:...`.
            "as_root" => {
                let data = serde_json::from_str(data).expect("JSON after the path");
                fake.respond("root GET", &path, 200, data);
            }
            "root_put" => fake.respond("root PUT", &path, 200, serde_json::Value::Null),
            "root_post" => fake.respond("root POST", &path, 200, json!(data)),
            "tmux" => fake.consoles().set_tmux(match value {
                "missing" => Tmux::Missing,
                "empty" => Tmux::Empty,
                "busy" => Tmux::Busy,
                _ => Tmux::Broken,
            }),
            // The installation writes: `write 0 - "text\r\n"`.
            "write" => {
                let text: String = serde_json::from_str(data).expect("a text of JSON");
                fake.consoles().write(text.as_bytes());
            }
            "leave_tmux" => fake.consoles().leave_tmux(value),
            "close_consoles" => fake.consoles().close_all(),
            "refuse_put" => fake.respond("PUT", &path, 500, json!(data)),
            "answer" => {
                let data = serde_json::from_str(data).expect("JSON after the path");
                fake.respond("GET", &path, 200, data);
            }
            _ => panic!("unknown command: {command}"),
        }
        println!("ok");
    }
}
