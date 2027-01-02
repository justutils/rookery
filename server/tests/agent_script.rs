//! Runs the real script against a real server, in a small false system.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Output;

use reqwest::Method;
use rookery::agents::protocol::{Item, Report, Source};
use rookery::guests::Label;
use serde_json::{Value, json};
use support::fake_pve::FakePve;
use support::{Admin, TestServer, node_input};
use tempfile::TempDir;
use tokio::process::Command;

const SCRIPT: &str = include_str!("../../agent/rookery-agent");
const UPGRADE: &str = include_str!("fixtures/agent/apt-upgrade.txt");
const DIST_UPGRADE: &str = include_str!("fixtures/agent/apt-dist-upgrade.txt");
const VERSIONS: &str = include_str!("fixtures/agent/pihole-versions");
const CARD: &str = "02:00:00:00:01:02";

/// A guest with programs that answer what was recorded.
struct Machine {
    root: TempDir,
}

impl Machine {
    fn new() -> Machine {
        let machine = Machine {
            root: tempfile::tempdir().unwrap(),
        };
        machine.write(
            "etc/os-release",
            "NAME=\"Debian\"\nID=debian\nVERSION_ID=\"13\"\n",
        );
        machine.write("sys/class/net/eth0/address", CARD);
        machine.write("sys/class/net/lo/address", "00:00:00:00:00:00");
        machine.write("run/systemd/system/x", "");
        for name in ["tcp", "tcp6", "udp", "udp6"] {
            machine.write(
                &format!("proc/net/{name}"),
                "  sl  local_address rem_address   st\n",
            );
        }
        machine.write("usr/local/sbin/x", "");
        machine.write("etc/systemd/system/x", "");
        machine.write("apt-upgrade", UPGRADE);
        machine.write("apt-dist-upgrade", DIST_UPGRADE);
        machine.program("id", "echo 0");
        machine.program("systemctl", "echo \"$*\" >> \"$ROOT/systemctl-calls\"");
        machine.program(
            "apt-get",
            "echo \"$*\" >> \"$ROOT/apt-calls\"
case \" $* \" in
*' update '*) [ ! -e \"$ROOT/apt-broken\" ] || { echo 'E: no mirror' >&2; exit 100; } ;;
*' -s '*' upgrade '*) cat \"$ROOT/apt-upgrade\" ;;
*' -s dist-upgrade '*) cat \"$ROOT/apt-dist-upgrade\" ;;
*) exit 1 ;;
esac",
        );
        let path = format!(
            "{}:/usr/sbin:/usr/bin:/sbin:/bin",
            machine.path("bin").display()
        );
        let script = SCRIPT.lines().map(|line| {
            if line == "ROOT=" {
                format!("ROOT='{}'; export ROOT", machine.root.path().display())
            } else if line.starts_with("PATH=") {
                format!("PATH='{path}'")
            } else {
                line.to_owned()
            }
        });
        let script: Vec<_> = script.collect();
        machine.write("script", &(script.join("\n") + "\n"));
        machine
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap_or_default()
    }

    fn program(&self, name: &str, text: &str) {
        self.write(&format!("bin/{name}"), &format!("#!/bin/sh\n{text}\n"));
        self.allow(&format!("bin/{name}"), 0o755);
    }

    fn allow(&self, path: &str, mode: u32) {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.path(path), mode).unwrap();
    }

    async fn run(&self, arguments: &[&str]) -> Output {
        let installed = self.path("usr/local/sbin/rookery-agent");
        let script = if installed.exists() && arguments[0] != "install" {
            installed
        } else {
            self.path("script")
        };
        let mut command = Command::new("dash");
        command.arg(script).args(arguments).env_clear();
        command.kill_on_drop(true).output().await.unwrap()
    }

    async fn install(&self, invitation: &Value, server: &TestServer, updates: &str) -> Output {
        let text = |name: &str| invitation[name].as_str().unwrap();
        let address = server.address.to_string();
        let arguments = ["install", &address, text("pin"), text("code"), updates];
        self.run(&arguments).await
    }

    fn with_pihole(&self, versions: &str) {
        self.program("pihole", "echo \"$*\" >> \"$ROOT/pihole-calls\"");
        self.write("etc/pihole/versions", versions);
    }
}

fn text(output: &Output) -> String {
    let all = [&output.stdout[..], &output.stderr[..]].concat();
    String::from_utf8(all).unwrap()
}

async fn add(admin: &Admin<'_>, fake: &FakePve) -> i64 {
    let (status, body) = admin
        .send(Method::POST, "/api/nodes", node_input(fake))
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["node"]["id"].as_i64().unwrap();
    for _ in 0..500 {
        if admin.server.state.guests.identity(id, 102).is_some() {
            return id;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no guests");
}

async fn invite(admin: &Admin<'_>, id: i64) -> Value {
    let path = format!("/api/nodes/{id}/guests/102/agent");
    let (status, body) = admin.send(Method::POST, &path, Value::Null).await;
    assert_eq!(status, 200, "{body}");
    body
}

/// Installs the agent and gives back its first report.
async fn first_report(machine: &Machine, updates: &str) -> Report {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let done = machine
        .install(&invite(&admin, id).await, &server, updates)
        .await;
    assert!(done.status.success(), "{}", text(&done));
    server.state.agents.report((id, 102)).expect("a report").1
}

fn source<'a>(report: &'a Report, name: &str) -> &'a Source {
    let mut all = report.sources.iter();
    all.find(|one| one.name == name).expect(name)
}

fn item(name: &str, old: Option<&str>, new: &str, security: bool) -> Item {
    Item {
        name: name.into(),
        old: old.map(str::to_owned),
        new: new.into(),
        security,
        by_hand: false,
    }
}

#[tokio::test]
async fn script_joins_and_reports() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let machine = Machine::new();
    machine.write("run/reboot-required", "");
    let invitation = invite(&admin, id).await;
    let done = machine.install(&invitation, &server, "no").await;
    assert!(done.status.success(), "{}", text(&done));
    let (_, report) = server.state.agents.report((id, 102)).unwrap();
    assert_eq!(report.agent, 1);
    assert_eq!(report.system, "debian 13");
    assert!(report.reboot && !report.updates_allowed && report.services.is_empty());
    assert_eq!(report.sources.len(), 1);
    let apt = source(&report, "apt");
    assert!(apt.can_update && apt.error.is_none());
    let mut by_hand = item("big-thing", Some("1.0"), "2.0", false);
    by_hand.by_hand = true;
    let expected = [
        item("bash", Some("5.2.37-2+b5"), "5.2.37-2+b10", false),
        item("bsdutils", Some("1:2.41-5"), "1:2.41.5-0+deb13u1", true),
        item("openssl", Some("3.5.1-1+deb13u1"), "3.5.10-1~deb13u1", true),
        item(
            "libheif1",
            Some("1.17.6-1ubuntu4.11"),
            "1.17.6-1ubuntu4.12",
            true,
        ),
        item("libnew", None, "2.0-1", false),
        by_hand,
    ];
    assert_eq!(apt.items, expected);

    let mode = |path: &str| machine.path(path).metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("etc/rookery/agent"), 0o700);
    assert_eq!(mode("etc/rookery/agent/key"), 0o600);
    assert_eq!(mode("usr/local/sbin/rookery-agent"), 0o755);
    assert!(
        machine
            .read("systemctl-calls")
            .contains("enable --now rookery-agent.timer")
    );

    // Within 6 hours it only asks.
    let looks = machine.read("apt-calls");
    assert!(machine.run(&["run"]).await.status.success());
    assert_eq!(machine.read("apt-calls"), looks);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(6 * 3600 + 60);
    let checked = std::fs::File::options()
        .write(true)
        .open(machine.path("etc/rookery/agent/checked"));
    checked.unwrap().set_modified(old).unwrap();
    assert!(machine.run(&["run"]).await.status.success());
    assert_ne!(machine.read("apt-calls"), looks);

    assert!(machine.run(&["remove"]).await.status.success());
    for path in [
        "etc/rookery/agent",
        "usr/local/sbin/rookery-agent",
        "etc/systemd/system/rookery-agent.timer",
        "etc/systemd/system/rookery-agent.service",
    ] {
        assert!(!machine.path(path).exists(), "{path}");
    }
    assert!(machine.path("etc/systemd/system/x").exists());
}

#[tokio::test]
async fn script_is_served() {
    let server = TestServer::start().await;
    let served = server.get("/agent/install").await;
    assert_eq!(served.text().await.unwrap(), SCRIPT);
}

#[tokio::test]
async fn other_key_gets_nothing() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let mut invitation = invite(&admin, id).await;
    let good = invitation["pin"].clone();
    invitation["pin"] = json!("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    let machine = Machine::new();
    let refused = machine.install(&invitation, &server, "no").await;
    assert!(!refused.status.success());
    assert!(text(&refused).contains("certificate"), "{}", text(&refused));
    assert!(!machine.path("etc/rookery").exists());
    // The code was not used.
    invitation["pin"] = good;
    let done = machine.install(&invitation, &server, "no").await;
    assert!(done.status.success(), "{}", text(&done));
    let settings = machine.read("etc/rookery/agent/settings");
    let changed = settings.replace(invitation["pin"].as_str().unwrap(), "AAAA");
    machine.write("etc/rookery/agent/settings", &changed);
    let (before, _) = server.state.agents.report((id, 102)).unwrap();
    server.clock.advance(5);
    assert!(!machine.run(&["check"]).await.status.success());
    assert_eq!(server.state.agents.report((id, 102)).unwrap().0, before);
}

#[tokio::test]
async fn wrong_code_writes_nothing() {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let mut invitation = invite(&admin, id).await;
    invitation["code"] = json!("wrong");
    let machine = Machine::new();
    let refused = machine.install(&invitation, &server, "no").await;
    assert!(!refused.status.success() && text(&refused).contains("code"));
    assert!(!machine.path("etc/rookery").exists());
}

#[tokio::test]
async fn pihole_is_a_source() {
    let machine = Machine::new();
    machine.with_pihole(VERSIONS);
    let report = first_report(&machine, "yes").await;
    let pihole = source(&report, "pihole");
    assert!(report.updates_allowed && pihole.can_update);
    assert_eq!(pihole.items, [item("Core", Some("v6.1.4"), "v6.2", false)]);
    assert!(machine.read("pihole-calls").contains("updatechecker"));
}

#[tokio::test]
async fn special_piholes_are_only_read() {
    for (from, to) in [
        ("FTL_BRANCH=master", "FTL_BRANCH=development"),
        ("CORE_HASH=aaaaaaaa", "DOCKER_VERSION=2026.10.0"),
    ] {
        let machine = Machine::new();
        machine.with_pihole(&VERSIONS.replacen(from, to, 1));
        assert!(!source(&first_report(&machine, "yes").await, "pihole").can_update);
    }
}

#[tokio::test]
async fn files_of_pihole_run_nothing() {
    let machine = Machine::new();
    let touched = machine.path("touched");
    let evil = format!("CORE_VERSION=$(touch {})\n", touched.display());
    machine.with_pihole(&VERSIONS.replace("CORE_VERSION=v6.1.4\n", &evil));
    let report = first_report(&machine, "no").await;
    assert!(!touched.exists());
    assert!(source(&report, "pihole").error.is_some());
}

#[tokio::test]
async fn custom_source() {
    let machine = Machine::new();
    let program = "#!/bin/sh\ncase $1 in\ndetect) printf 'My app\\tyes\\n' ;;\n\
                   check) printf 'app\\t1.0\\t1.1\\tsecurity\\n' ;;\nesac\n";
    let folder = "etc/rookery/sources.d";
    for name in ["my-app", "loose", "apt", "Bad_Name"] {
        machine.write(&format!("{folder}/{name}"), program);
        machine.allow(&format!("{folder}/{name}"), 0o755);
    }
    machine.allow(&format!("{folder}/loose"), 0o775);
    machine.allow(folder, 0o755);
    let report = first_report(&machine, "no").await;
    let app = source(&report, "my-app");
    assert_eq!((app.title.as_str(), app.can_update), ("My app", true));
    assert_eq!(app.items, [item("app", Some("1.0"), "1.1", true)]);
    let loose = source(&report, "loose");
    assert!(loose.error.is_some() && !loose.can_update && loose.items.is_empty());
    assert_eq!(source(&report, "apt").items.len(), 6);
    assert_eq!(report.sources.len(), 3);

    machine.allow(folder, 0o777);
    let report = first_report(&machine, "no").await;
    assert!(source(&report, "my-app").error.is_some());
}

#[tokio::test]
async fn services_of_the_network() {
    let line = |address: &str, state: &str| format!("   1: {address} 00000000:0000 {state} 0\n");
    let cases: [(&str, String, &[Label]); 7] = [
        ("udp", line("00000000:0035", "07"), &[Label::Dns]),
        ("udp", line("3500007F:0035", "07"), &[]),
        ("tcp", line("140200C0:0035", "0A"), &[Label::Dns]),
        ("tcp", line("140200C0:0035", "01"), &[]),
        ("udp", line("00000000:0043", "07"), &[Label::Dhcp]),
        (
            "udp6",
            line("00000000000000000000000000000000:0035", "07"),
            &[Label::Dns],
        ),
        (
            "udp6",
            line("00000000000000000000000001000000:0035", "07"),
            &[],
        ),
    ];
    for (file, text, labels) in cases {
        let machine = Machine::new();
        machine.write(&format!("proc/net/{file}"), &format!("  sl  local\n{text}"));
        assert_eq!(
            first_report(&machine, "no").await.services,
            labels,
            "{text}"
        );
    }
}

#[tokio::test]
async fn one_source_fails() {
    let machine = Machine::new();
    machine.write("apt-broken", "");
    machine.with_pihole(VERSIONS);
    let report = first_report(&machine, "no").await;
    let apt = source(&report, "apt");
    assert_eq!(apt.error.as_deref(), Some("E: no mirror"));
    assert!(apt.items.is_empty());
    assert_eq!(source(&report, "pihole").items.len(), 1);
}

#[tokio::test]
async fn not_a_known_system() {
    let server = TestServer::start().await;
    let invitation = json!({ "pin": "AAAA", "code": "x" });
    let alpine = Machine::new();
    alpine.write("etc/os-release", "ID=alpine\nVERSION_ID=3.22\n");
    let simple = Machine::new();
    std::fs::remove_dir_all(simple.path("run/systemd")).unwrap();
    let user = Machine::new();
    user.program("id", "echo 1000");
    for (machine, word) in [(alpine, "Debian"), (simple, "systemd"), (user, "root")] {
        let refused = machine.install(&invitation, &server, "no").await;
        assert!(!refused.status.success());
        assert!(text(&refused).contains(word), "{}", text(&refused));
        assert!(!machine.path("etc/rookery").exists());
        assert!(!machine.path("apt-calls").exists());
    }
}
