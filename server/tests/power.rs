mod support;

use std::time::Duration;

use reqwest::Method;
use rookery::power::{magic_packet, send_wol};
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, WAKE_PORT, node_input};
use tokio::net::UdpSocket;

const STATUS: &str = "/nodes/node-a/status";
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];

async fn listen_for_wake() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    WAKE_PORT.set(socket.local_addr().unwrap().port());
    socket
}

async fn packets(socket: &UdpSocket) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut buffer = [0; 200];
    while let Ok(result) =
        tokio::time::timeout(Duration::from_millis(200), socket.recv(&mut buffer)).await
    {
        found.push(buffer[..result.unwrap()].to_vec());
    }
    found
}

async fn add(admin: &Admin<'_>, fake: &FakePve, change: impl FnOnce(&mut Value)) -> i64 {
    let mut input = node_input(fake);
    input["broadcast"] = json!("127.0.0.1");
    change(&mut input);
    let (status, body) = admin.send(Method::POST, "/api/nodes", input).await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    admin.wait_for(id, |entry| state(entry) == "online").await;
    id
}

fn state(entry: &Value) -> &str {
    entry["view"]["state"].as_str().unwrap()
}

async fn post(admin: &Admin<'_>, id: i64, action: &str) -> (u16, Value) {
    let url = format!("/api/nodes/{id}/{action}");
    admin.send(Method::POST, &url, Value::Null).await
}

#[test]
fn magic_packet_layout() {
    let packet = magic_packet(MAC);
    assert_eq!(packet[..6], [0xff; 6]);
    assert_eq!(packet[6..], MAC.repeat(16));
}

#[tokio::test]
async fn wol_reaches_the_address() {
    let socket = listen_for_wake().await;
    send_wol(MAC, socket.local_addr().unwrap()).unwrap();
    assert_eq!(packets(&socket).await, vec![magic_packet(MAC).to_vec(); 3]);
}

#[tokio::test]
async fn double_start_sends_once() {
    let socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |_| ()).await;
    fake.stop();
    admin.wait_for(id, |entry| state(entry) == "off").await;

    let (first, second) = tokio::join!(post(&admin, id, "start"), post(&admin, id, "start"));
    let mut statuses = [first.0, second.0];
    statuses.sort();
    assert_eq!(statuses, [202, 409]);
    let (accepted, refused) = if first.0 == 202 {
        (first.1, second.1)
    } else {
        (second.1, first.1)
    };
    assert_eq!(state(&accepted), "starting");
    assert_eq!(refused["error"]["code"], "busy");
    assert_eq!(packets(&socket).await.len(), 3);
}

#[tokio::test]
async fn start_without_mac_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |input| input["mac"] = Value::Null).await;
    fake.stop();
    admin.wait_for(id, |entry| state(entry) == "off").await;
    let (status, body) = post(&admin, id, "start").await;
    assert_eq!((status, &body["error"]["code"]), (422, &json!("no_mac")));
}

#[tokio::test]
async fn start_when_on_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |_| ()).await;
    let (status, body) = post(&admin, id, "start").await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("already_on"))
    );
}

#[tokio::test]
async fn shutdown_calls_proxmox() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |input| input["mode"] = json!("always")).await;
    let (status, body) = post(&admin, id, "shutdown").await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(state(&body), "stopping");
    let sent: Vec<_> = fake
        .requests()
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| (request.path, request.body))
        .collect();
    assert_eq!(sent, [(STATUS.to_owned(), "command=shutdown".to_owned())]);
    assert_eq!(post(&admin, id, "reboot").await.0, 409);

    fake.stop();
    admin
        .wait_for(id, |entry| state(entry) == "stopped_by_user")
        .await;
}

#[tokio::test]
async fn reboot_ends_when_the_node_is_back() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |_| ()).await;
    let (status, body) = post(&admin, id, "reboot").await;
    assert_eq!((status, state(&body)), (202, "rebooting"));
    assert!(fake.requests().iter().any(|r| r.body == "command=reboot"));
    server.clock.advance(60);
    fake.respond("GET", STATUS, 200, json!({ "uptime": 5 }));
    admin.wait_for(id, |entry| state(entry) == "online").await;
}

#[tokio::test]
async fn refused_shutdown_keeps_state() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let reason = "Permission check failed (/nodes/node-a, Sys.PowerMgmt)";
    fake.respond("POST", STATUS, 403, json!(reason));
    for hosts_panel in [false, true] {
        let id = add(&admin, &fake, |input| {
            input["hosts_panel"] = json!(hosts_panel)
        })
        .await;
        let (status, body) = post(&admin, id, "shutdown").await;
        assert_eq!(status, 403);
        assert_eq!(body["error"]["message"], reason);
        assert_eq!(state(&admin.node(id).await), "online");
        let saved = server.state.nodes.saved_state(id).await.unwrap();
        assert_eq!(saved, rookery::state::Saved::default());
        let url = format!("/api/nodes/{id}");
        admin.send(Method::DELETE, &url, Value::Null).await;
    }
}

#[tokio::test]
async fn panel_host_intent_is_saved_first() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |input| input["hosts_panel"] = json!(true)).await;
    let slow = Duration::from_secs(2);
    fake.respond_after(slow, "POST", STATUS, 200, Value::Null);
    let check = async {
        while !fake.requests().iter().any(|r| r.method == "POST") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        server.state.nodes.saved_state(id).await.unwrap()
    };
    let saved = tokio::select! {
        saved = check => saved,
        _ = post(&admin, id, "shutdown") => panic!("answered before the check"),
    };
    assert!(saved.transition.is_some());
}

#[tokio::test]
async fn preview_lists_running_guests() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |input| input["hosts_panel"] = json!(true)).await;
    let url = format!("/api/nodes/{id}/shutdown-preview");
    let (status, body) = admin.get(&url).await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({
            "running": [
                { "vmid": 101, "name": "guest-101", "labels": [], "kind": "vm" },
                { "vmid": 102, "name": "guest-102", "labels": [], "kind": "container" },
            ],
            "hosts_panel": true,
        })
    );

    // Without the privilege Proxmox answers with an empty list, which would be a lie.
    let permissions = json!({ "/": { "Sys.Audit": 1, "Sys.PowerMgmt": 1 } });
    fake.respond("GET", "/access/permissions", 200, permissions);
    assert_eq!(admin.get(&url).await.1["running"], Value::Null);
}

#[tokio::test]
async fn dismiss_clears_a_failed_start() {
    let _socket = listen_for_wake().await;
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |_| ()).await;
    fake.stop();
    admin.wait_for(id, |entry| state(entry) == "off").await;
    post(&admin, id, "start").await;
    server.clock.advance(300);
    let entry = admin.wait_for(id, |entry| state(entry) == "error").await;
    assert_eq!(entry["view"]["reason"], "start_timeout");
    let (status, body) = post(&admin, id, "dismiss").await;
    assert_eq!((status, state(&body)), (202, "off"));
}

#[tokio::test]
async fn unknown_node_is_not_found() {
    let server = TestServer::start().await;
    let admin = server.set_up().await;
    for action in ["start", "shutdown", "reboot", "dismiss"] {
        assert_eq!(post(&admin, 7, action).await.0, 404);
    }
    assert_eq!(admin.get("/api/nodes/7/shutdown-preview").await.0, 404);
}

#[tokio::test]
async fn a_closed_page_does_not_lose_the_shutdown() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake, |_| ()).await;
    let slow = Duration::from_millis(300);
    fake.respond_after(slow, "POST", STATUS, 200, Value::Null);

    let request = admin
        .request(Method::POST, &format!("/api/nodes/{id}/shutdown"))
        .send();
    // On a busy computer the request can take a while to get there.
    let arrived = async {
        while !fake.requests().iter().any(|one| one.method == "POST") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        _ = request => panic!("the page left before the answer"),
        () = arrived => {}
    }

    admin.wait_for(id, |entry| state(entry) == "stopping").await;
}
