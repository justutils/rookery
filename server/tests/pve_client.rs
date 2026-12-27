mod support;

use std::time::{Duration, Instant};

use rookery::pve::{
    GuestKind, Level, NodeCommand, Outcome, Permissions, PveClient, PveError, Range,
    read_fingerprint,
};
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
    assert_eq!((status.cpu, status.cores()), (0.05, 4));
    assert_eq!(status.memory.used, 2_100_000_000);
    assert_eq!(status.rootfs.total, 100_000_000_000);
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

fn queries(fake: &FakePve, path: &str) -> Vec<String> {
    let requests = fake.requests().into_iter();
    let found = requests.filter(|request| request.path == format!("/nodes/node-a{path}"));
    found.map(|request| request.query).collect()
}

#[tokio::test]
async fn inactive_storages_are_left_out() {
    let fake = FakePve::start().await;
    let storages = client(&fake).storages("node-a").await.unwrap();
    let found: Vec<_> = storages
        .iter()
        .map(|storage| (storage.name.as_str(), storage.used, storage.shared))
        .collect();
    assert_eq!(
        found,
        [
            ("local", 20_000_000_000, false),
            ("local-lvm", 475_000_000_000, false)
        ]
    );
}

#[tokio::test]
async fn guests_include_the_stopped_ones() {
    let fake = FakePve::start().await;
    let guests = client(&fake).guests("node-a").await.unwrap();
    let found: Vec<_> = guests
        .iter()
        .map(|guest| (guest.vmid, guest.running))
        .collect();
    assert_eq!(
        found,
        [(101, true), (102, true), (103, false), (104, false)]
    );
}

#[tokio::test]
async fn history_keeps_gaps() {
    let fake = FakePve::start().await;
    let samples = client(&fake).history("node-a", Range::Hour).await.unwrap();
    assert_eq!(samples.len(), 60);
    assert_eq!(samples[0].cpu, Some(0.05));
    assert_eq!(samples[0].cores, Some(4.0));
    assert_eq!(samples[0].net_in, Some(1500.5));
    assert_eq!(samples[20].time, samples[0].time + 1200);
    assert_eq!((samples[20].cpu, samples[20].memory_used), (None, None));
    assert_eq!(queries(&fake, "/rrddata"), ["timeframe=hour&cf=AVERAGE"]);
}

#[tokio::test]
async fn tasks_have_an_outcome() {
    let fake = FakePve::start().await;
    let tasks = client(&fake).tasks("node-a", 50).await.unwrap();
    let found: Vec<_> = tasks
        .iter()
        .map(|task| (task.kind.as_str(), task.target.as_str(), task.outcome))
        .collect();
    assert_eq!(
        found,
        [
            ("vzdump", "", Outcome::Running),
            ("qmstart", "101", Outcome::Ok),
            ("aptupdate", "", Outcome::Warning),
            ("vzstart", "102", Outcome::Failed)
        ]
    );
    assert_eq!(tasks[0].ended, None);
    assert_eq!(tasks[3].message, "redacted");
    assert_eq!(queries(&fake, "/tasks"), ["source=all&limit=50"]);
}

#[tokio::test]
async fn last_update_check_is_the_end_of_its_task() {
    let fake = FakePve::start().await;
    let client = client(&fake);
    fake.respond("GET", "/nodes/node-a/tasks", 200, json!([]));
    assert_eq!(client.last_update_check("node-a").await.unwrap(), None);
    let task = json!([{ "upid": "x", "type": "aptupdate", "id": "", "user": "root@pam",
        "starttime": 100, "endtime": 160, "status": "OK" }]);
    fake.respond("GET", "/nodes/node-a/tasks", 200, task);
    assert_eq!(client.last_update_check("node-a").await.unwrap(), Some(160));
    assert_eq!(
        queries(&fake, "/tasks")[0],
        "typefilter=aptupdate&statusfilter=ok&limit=1"
    );
}

#[tokio::test]
async fn journal_asks_for_levels() {
    let fake = FakePve::start().await;
    let records = include_str!("fixtures/pve/journal-structured.json");
    let records = serde_json::from_str(records).unwrap();
    fake.respond("GET", "/nodes/node-a/journal", 200, records);
    let entries = client(&fake)
        .journal("node-a", Some(Level::Warning), 100)
        .await
        .unwrap();
    assert_eq!(
        queries(&fake, "/journal"),
        ["lastentries=100&structured=1&priority=4"]
    );
    let levels: Vec<_> = entries.iter().map(|entry| entry.level).collect();
    // The message without a priority counts as info.
    assert_eq!(
        levels,
        [Some(Level::Error), Some(Level::Warning), Some(Level::Info)]
    );
    assert_eq!(entries[0].time, Some(1_799_999_880));
    assert_eq!(entries[0].source, "service");
    assert_eq!(entries[0].message, "message");
}

#[tokio::test]
async fn old_journal_has_no_levels() {
    let fake = FakePve::start().await;
    let entries = client(&fake).journal("node-a", None, 100).await.unwrap();
    assert_eq!(queries(&fake, "/journal"), ["lastentries=100"]);
    let lines: Vec<_> = entries.iter().map(|entry| entry.message.as_str()).collect();
    assert_eq!(
        lines,
        [
            "Dec 23 22:14:05 node-a service[1]: message",
            "-- Reboot --",
            "Dec 23 22:15:05 node-a service[1]: message"
        ]
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.level.is_none() && entry.time.is_none())
    );
}

#[tokio::test]
async fn reads_updates() {
    let fake = FakePve::start().await;
    let packages = client(&fake).pending_updates("node-a").await.unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0].name, "bash");
    assert_eq!(packages[0].old.as_deref(), Some("5.2.37-2"));
    assert_eq!(packages[0].new, "5.2.37-2+deb13u1");
    assert_eq!(packages[1].old, None);
}

#[tokio::test]
async fn newer_kernel_is_waiting() {
    let fake = FakePve::start().await;
    let client = client(&fake);
    assert_eq!(client.waiting_kernel("node-a").await.unwrap(), None);
    let versions = |kernels: &[&str]| {
        let mut list = vec![json!({ "Package": "proxmox-ve", "RunningKernel": "6.17.2-1-pve" })];
        list.extend(
            kernels
                .iter()
                .map(|name| json!({ "Package": name, "CurrentState": "Installed" })),
        );
        json!(list)
    };
    for (kernels, wanted) in [
        (
            &[
                "proxmox-kernel-6.17.9-1-pve-signed",
                "proxmox-kernel-6.17.10-1-pve-signed",
            ][..],
            Some("6.17.10-1-pve"),
        ),
        (
            &["proxmox-kernel-6.14.11-4-pve-signed", "proxmox-kernel-6.18"][..],
            None,
        ),
        (&["pve-kernel-7.0.1-1-pve"][..], Some("7.0.1-1-pve")),
    ] {
        fake.respond("GET", "/nodes/node-a/apt/versions", 200, versions(kernels));
        let found = client.waiting_kernel("node-a").await.unwrap();
        assert_eq!(found.as_deref(), wanted);
    }
}
