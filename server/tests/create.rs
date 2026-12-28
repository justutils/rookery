mod support;

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};

const NODE: &str = "/nodes/node-a";

async fn add(server: &TestServer, admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    admin
        .wait_for(id, |entry| entry["view"]["state"] == "online")
        .await;
    while server.state.guests.get(id, 102).is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    id
}

fn container() -> Value {
    json!({
        "type": "container", "vmid": 105, "name": "web", "template": "local:vztmpl/debian.tar.zst",
        "password": "12345", "storage": "local-lvm", "disk_gib": 4, "memory": 512, "swap": 0,
        "net": { "bridge": "vmbr0", "v4": { "type": "dhcp" } },
    })
}

fn posts(fake: &FakePve) -> usize {
    let requests = fake.requests().into_iter();
    requests.filter(|request| request.method == "POST").count()
}

#[tokio::test]
async fn options_come_from_the_node() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let list = json!([
        { "vmid": 101, "name": "guest-101", "status": "stopped" },
        { "vmid": 900, "name": "debian", "status": "stopped", "template": 1 },
        { "vmid": 901, "name": "plain", "status": "stopped", "template": 1 },
        { "vmid": 902, "name": "old", "status": "stopped", "template": 1 },
    ]);
    fake.respond("GET", &format!("{NODE}/qemu"), 200, list);
    let cloud = json!({
        "boot": "order=ide2;virtio0", "ide2": "local-lvm:vm-900-cloudinit,media=cdrom,size=4M",
        "scsi0": "local-lvm:base-900-disk-1,size=1G", "virtio0": "local-lvm:base-900-disk-0,size=3G",
    });
    fake.respond("GET", &format!("{NODE}/qemu/900/config"), 200, cloud);
    let plain = json!({ "boot": "c", "scsi0": "local-lvm:base-901-disk-0,size=8G" });
    fake.respond("GET", &format!("{NODE}/qemu/901/config"), 200, plain);
    let old = json!({
        "bootdisk": "virtio0", "scsi0": "local-lvm:base-902-disk-0,size=1G",
        "virtio0": "local-lvm:base-902-disk-1,size=9G",
    });
    fake.respond("GET", &format!("{NODE}/qemu/902/config"), 200, old);
    let id = add(&server, &admin, &fake).await;
    let (status, found) = admin.get(&format!("/api/nodes/{id}/create-options")).await;
    assert_eq!((status, &found["problems"]), (200, &json!([])));
    assert_eq!(found["free_id"], 103);
    let names = |list: &Value| -> Vec<String> {
        let list = list.as_array().unwrap().iter();
        list.map(|one| one["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&found["containers"]), ["local-lvm"]);
    assert_eq!(names(&found["vms"]), ["local-lvm"]);
    assert_eq!(names(&found["template_storages"]), ["local"]);
    assert_eq!(names(&found["bridges"]), ["vmbr0", "vmbr1"]);
    assert_eq!(found["templates"][0]["size"], 130_000_000);
    assert_eq!(
        found["images"][0]["id"],
        "local:iso/debian-13.1.0-amd64-netinst.iso"
    );
    assert_eq!(
        found["vm_templates"],
        json!([
            { "vmid": 900, "name": "debian", "cloud_init": true,
              "disk": { "name": "virtio0", "size": "3G" } },
            { "vmid": 901, "name": "plain", "cloud_init": false,
              "disk": { "name": "scsi0", "size": "8G" } },
            { "vmid": 902, "name": "old", "cloud_init": false,
              "disk": { "name": "virtio0", "size": "9G" } },
        ])
    );
}

#[tokio::test]
async fn one_broken_storage_does_not_hide_the_others() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let storage = |name: &str| json!({ "storage": name, "type": "nfs", "active": 1, "content": "iso,vztmpl" });
    let list = json!([storage("local"), storage("broken")]);
    fake.respond("GET", &format!("{NODE}/storage"), 200, list);
    let path = format!("{NODE}/storage/broken/content");
    fake.respond("GET", &path, 500, json!("mount error"));
    let id = add(&server, &admin, &fake).await;
    let (_, found) = admin.get(&format!("/api/nodes/{id}/create-options")).await;
    assert_eq!(found["templates"].as_array().unwrap().len(), 1);
    assert_eq!(found["images"].as_array().unwrap().len(), 1);
    let problems = found["problems"].as_array().unwrap();
    let problems: Vec<_> = problems.iter().filter_map(Value::as_str).collect();
    let broken = |text: &&str| text.starts_with("broken: ") && text.contains("mount error");
    assert!(problems.iter().any(broken), "{problems:?}");
    // The two readings of one storage fail for one reason.
    assert_eq!(problems.iter().filter(|text| broken(text)).count(), 1);
}

/// A storage that hangs must not slow down the dialogs that do not need it.
#[tokio::test]
async fn options_can_be_only_a_part() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.forget_requests();
    let path = format!("/api/nodes/{id}/create-options?only=");
    let (_, found) = admin.get(&format!("{path}bridges")).await;
    assert_eq!(found["bridges"][0]["name"], "vmbr0");
    assert_eq!(found["containers"], json!([]));
    let (_, found) = admin.get(&format!("{path}storages")).await;
    assert_eq!(found["containers"][0]["name"], "local-lvm");
    assert_eq!(found["bridges"], json!([]));
    let slow = |path: &str| path.ends_with("/content") || path.contains("nextid");
    assert!(!fake.requests().iter().any(|one| slow(&one.path)));
    assert_eq!(admin.get(&format!("{path}x")).await.0, 400);
}

#[tokio::test]
async fn id_is_checked_before_the_password() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let mut new = container();
    new["privileged"] = json!(true);
    new["vmid"] = json!(102);
    let path = format!("/api/nodes/{id}/guests");
    let (status, body) = admin.send(Method::POST, &path, new).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("id_taken")));
}

#[tokio::test]
async fn creation_answers_with_the_job() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    fake.respond("POST", &format!("{NODE}/lxc"), 200, json!("UPID:x"));
    let id = add(&server, &admin, &fake).await;
    let path = format!("/api/nodes/{id}/guests");
    let (status, job) = admin.send(Method::POST, &path, container()).await;
    assert_eq!((status, &job["action"]), (202, &json!("create")));
    assert_eq!(
        (&job["vmid"], &job["kind"]),
        (&json!(105), &json!("container"))
    );
    assert!(!job.to_string().contains("12345"));
}

#[tokio::test]
async fn wrong_values_name_the_field() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let path = format!("/api/nodes/{id}/guests");
    for (field, value, code) in [
        ("name", json!("a b"), "create_name"),
        ("password", json!(""), "create_no_way_in"),
        ("net", json!({ "bridge": "" }), "create_bridge"),
        (
            "net",
            json!({ "bridge": "vmbr0", "v6": { "type": "static", "address": "x" } }),
            "create_address6",
        ),
        (
            "net",
            json!({ "bridge": "vmbr0", "v6": { "type": "static", "address": "2001:db8::21/64", "gateway": "x" } }),
            "create_gateway6",
        ),
        ("privileged", json!(true), "root_password_needed"),
        ("vmid", json!(102), "id_taken"),
    ] {
        let mut new = container();
        new[field] = value;
        let (status, body) = admin.send(Method::POST, &path, new).await;
        assert_eq!(body["error"]["code"], code);
        let expected = match code {
            "id_taken" => 409,
            "root_password_needed" => 403,
            _ => 422,
        };
        assert_eq!(status, expected);
    }
    assert_eq!(posts(&fake), 0);
}

#[tokio::test]
async fn node_off_is_refused() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    fake.stop();
    admin
        .wait_for(id, |entry| entry["view"]["state"] != "online")
        .await;
    let path = format!("/api/nodes/{id}/guests");
    let (status, body) = admin.send(Method::POST, &path, container()).await;
    assert_eq!((status, &body["error"]["code"]), (409, &json!("node_off")));
}

#[tokio::test]
async fn official_template_is_downloaded() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&server, &admin, &fake).await;
    let path = format!("/api/nodes/{id}/official-templates");
    let (status, list) = admin.get(&path).await;
    assert_eq!((status, &list[1]["os"]), (200, &json!("debian-13")));
    let upid = "UPID:node-a:0000000A:00000001:6B49D200:download:x:user@pve!panel:";
    fake.respond("POST", &format!("{NODE}/aplinfo"), 200, json!(upid));
    let wanted = json!({ "storage": "local", "name": list[1]["name"] });
    let (status, body) = admin.send(Method::POST, &path, wanted).await;
    assert_eq!((status, &body["upid"]), (202, &json!(upid)));
    let ended = json!({ "status": "stopped", "exitstatus": "wrong checksum" });
    fake.respond("GET", &format!("{NODE}/tasks/{upid}/status"), 200, ended);
    let (_, state) = admin
        .get(&format!("/api/nodes/{id}/task-state?upid={upid}"))
        .await;
    let expected = json!({ "outcome": "failed", "message": "wrong checksum" });
    assert_eq!(state, expected);
}
