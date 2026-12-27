mod support;

use std::time::{Duration, Instant};

use rookery::pve::{GuestKind, NodeCommand, Permissions, PveClient, PveError, read_fingerprint};
use serde_json::json;
use support::fake_pve::{FakePve, SECRET};

fn client(fake: &FakePve) -> PveClient {
    PveClient::new(fake.endpoint(), &fake.fingerprint(), FakePve::token()).unwrap()
}

#[tokio::test]
async fn reads_the_fingerprint() {
    let fake = FakePve::start().await;
    let found = read_fingerprint(&fake.endpoint()).await.unwrap();
    assert_eq!(found, fake.fingerprint());
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn sends_the_token_and_reads_the_data() {
    let fake = FakePve::start().await;
    let client = client(&fake);
    assert_eq!(client.version().await.unwrap().version, "9.1.2");
    assert_eq!(client.node_name().await.unwrap(), "node-a");
    let status = client.node_status("node-a").await.unwrap();
    assert_eq!(status.uptime, 1_036_800);
    assert_eq!(
        fake.requests()[0].authorization,
        format!("PVEAPIToken=user@pve!panel={SECRET}")
    );
}

#[tokio::test]
async fn wrong_fingerprint_sends_nothing() {
    let fake = FakePve::start().await;
    let other = ["AA"; 32].join(":");
    let client = PveClient::new(fake.endpoint(), &other, FakePve::token()).unwrap();
    match client.version().await {
        Err(PveError::FingerprintMismatch { found }) => assert_eq!(found, fake.fingerprint()),
        other => panic!("{other:?}"),
    }
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn standalone_node_has_no_cluster() {
    let fake = FakePve::start().await;
    assert_eq!(client(&fake).cluster_name().await.unwrap(), None);
}

#[tokio::test]
async fn cluster_is_detected() {
    let fake = FakePve::start().await;
    let entries = json!([
        { "type": "cluster", "id": "cluster", "name": "lab", "nodes": 2, "quorate": 1 },
        { "type": "node", "id": "node/node-b", "name": "node-b", "local": 0 },
        { "type": "node", "id": "node/node-a", "name": "node-a", "local": 1 },
    ]);
    fake.respond("GET", "/cluster/status", 200, entries);
    let client = client(&fake);
    assert_eq!(client.cluster_name().await.unwrap().as_deref(), Some("lab"));
    assert_eq!(client.node_name().await.unwrap(), "node-a");
}

#[test]
fn permissions_follow_propagation() {
    let read = |value| serde_json::from_value::<Permissions>(value).unwrap();
    let propagated = read(json!({ "/": { "Sys.Audit": 1 } }));
    assert!(propagated.has("/", "Sys.Audit"));
    assert!(propagated.has("/nodes/node-a", "Sys.Audit"));
    assert!(!propagated.has("/nodes/node-a", "Sys.PowerMgmt"));

    let local = read(json!({ "/": { "Sys.Audit": 0 } }));
    assert!(local.has("/", "Sys.Audit"));
    assert!(!local.has("/nodes/node-a", "Sys.Audit"));

    // Proxmox lets a deeper path replace what comes from above.
    let replaced = read(json!({
        "/": { "Sys.PowerMgmt": 1 },
        "/nodes": { "Sys.Audit": 1 },
    }));
    assert!(!replaced.has("/nodes/node-a", "Sys.PowerMgmt"));
}

#[tokio::test]
async fn running_guests_skips_templates_and_stopped() {
    let fake = FakePve::start().await;
    let guests = client(&fake).running_guests("node-a").await.unwrap();
    let found: Vec<_> = guests
        .iter()
        .map(|guest| (guest.vmid, guest.name.as_str(), guest.kind))
        .collect();
    assert_eq!(
        found,
        [
            (101, "guest-101", GuestKind::Vm),
            (102, "guest-102", GuestKind::Container)
        ]
    );
}

#[tokio::test]
async fn commands_reach_the_node() {
    let fake = FakePve::start().await;
    let client = client(&fake);
    client
        .node_command("node-a", NodeCommand::Reboot)
        .await
        .unwrap();
    let request = &fake.requests()[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/nodes/node-a/status");
    assert_eq!(request.body, "command=reboot");
}

#[tokio::test]
async fn closed_port_is_unreachable() {
    let fake = FakePve::start().await;
    let client = client(&fake);
    client.version().await.unwrap();
    fake.stop();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let error = client.version().await.unwrap_err();
    assert!(matches!(error, PveError::Unreachable(_)), "{error:?}");
}

#[tokio::test]
async fn slow_node_times_out() {
    let fake = FakePve::start().await;
    fake.respond_after(Duration::from_secs(30), "GET", "/version", 200, json!({}));
    let start = Instant::now();
    let error = client(&fake).version().await.unwrap_err();
    assert!(matches!(error, PveError::Unreachable(_)), "{error:?}");
    assert!(start.elapsed() < Duration::from_secs(6));
}

#[tokio::test]
async fn unauthorized_is_not_unreachable() {
    let fake = FakePve::start().await;
    fake.fail_all(401, "no such token");
    let error = client(&fake).version().await.unwrap_err();
    assert!(matches!(error, PveError::Unauthorized), "{error:?}");
}

#[tokio::test]
async fn refusals_keep_the_reason() {
    let fake = FakePve::start().await;
    let reason = "Permission check failed (/nodes/node-a, Sys.PowerMgmt)";
    fake.respond("POST", "/nodes/node-a/status", 403, json!(reason));
    let client = client(&fake);
    match client.node_command("node-a", NodeCommand::Shutdown).await {
        Err(PveError::Forbidden(found)) => assert_eq!(found, reason),
        other => panic!("{other:?}"),
    }
    fake.respond("GET", "/version", 500, json!("out of coffee"));
    match client.version().await {
        Err(PveError::Api { status, message }) => {
            assert_eq!((status, message.as_str()), (500, "out of coffee"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn unexpected_answer_is_invalid() {
    let fake = FakePve::start().await;
    fake.respond("GET", "/version", 200, json!("text"));
    let error = client(&fake).version().await.unwrap_err();
    assert!(matches!(error, PveError::Invalid(_)), "{error:?}");
}

#[test]
fn token_is_hidden_in_debug() {
    let text = format!("{:?}", FakePve::token());
    assert!(text.contains("user@pve!panel"));
    assert!(!text.contains(SECRET));
}
