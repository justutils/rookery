//! Runs the real script against a real server, in a small false system.

mod support;

use std::time::Duration;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Output;

use rookery::agents::protocol::{Item, Report, Source};
use rookery::guests::Label;
use serde_json::{Value, json};
use support::TestServer;
use support::agent::{CARD, add, invitation as invited};
use support::fake_pve::FakePve;
use tempfile::TempDir;
use tokio::process::Command;

const SCRIPT: &str = include_str!("../../agent/rookery-agent");
const UPGRADE: &str = include_str!("fixtures/agent/apt-upgrade.txt");
const DIST_UPGRADE: &str = include_str!("fixtures/agent/apt-dist-upgrade.txt");
const VERSIONS: &str = include_str!("fixtures/agent/pihole-versions");

/// A guest with programs that answer what was recorded.
struct Machine {
    root: TempDir,
}

impl Machine {
    /// With updates that are quick to fail.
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
        machine.program("dpkg", "cat \"$ROOT/dpkg-audit\" 2> /dev/null; true");
        machine.program("hostname", "echo 127.0.0.1");
        // By hand is what stays.
        machine.write(
            "upgrade",
            "echo installing; sed -i /big-thing/!d \"$ROOT/apt-upgrade\" \"$ROOT/apt-dist-upgrade\"",
        );
        machine.program("systemctl", "echo \"$*\" >> \"$ROOT/systemctl-calls\"");
        machine.program(
            "apt-get",
            "echo \"$*\" >> \"$ROOT/apt-calls\"
case \" $* \" in
*' update '*) [ ! -e \"$ROOT/apt-broken\" ] || { echo 'E: no mirror' >&2; exit 100; } ;;
*' -s '*' upgrade '*) cat \"$ROOT/apt-upgrade\" ;;
*' -s dist-upgrade '*) cat \"$ROOT/apt-dist-upgrade\" ;;
*' upgrade '*) . \"$ROOT/upgrade\" ;;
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
            } else if line == "PAUSE=5" {
                "PAUSE=0.1".to_owned()
            } else if line == "PATIENCE=60" {
                "PATIENCE=2".to_owned()
            } else if line == "DNS_PORT=53" {
                format!(
                    "DNS_PORT=$(cat '{}' 2> /dev/null)",
                    machine.path("dns-port").display()
                )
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

/// Installs the agent and gives back its first report.
async fn first_report(machine: &Machine, updates: &str) -> Report {
    let (server, fake) = (TestServer::start().await, FakePve::start().await);
    let admin = server.set_up().await;
    let id = add(&admin, &fake).await;
    let done = machine
        .install(&invited(&admin, id).await, &server, updates)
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
    let invitation = invited(&admin, id).await;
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
    let mut invitation = invited(&admin, id).await;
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
    let mut invitation = invited(&admin, id).await;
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

/// A guest whose agent can install, and a page that asks for it.
struct Installing {
    server: TestServer,
    fake: FakePve,
    machine: Machine,
    cookie: String,
    id: i64,
}

impl Installing {
    async fn new(machine: Machine) -> Installing {
        let (server, fake) = (TestServer::start().await, FakePve::start().await);
        let admin = server.set_up().await;
        let cookie = admin.cookie.clone();
        let id = add(&admin, &fake).await;
        let invitation = invited(&admin, id).await;
        let done = machine.install(&invitation, &server, "yes").await;
        assert!(done.status.success(), "{}", text(&done));
        Installing {
            server,
            fake,
            machine,
            cookie,
            id,
        }
    }

    async fn ask(&self, source: &str) -> i64 {
        let admin = self.server.with_cookie(self.cookie.clone()).await;
        let path = format!("/api/nodes/{}/guests/102/updates/install", self.id);
        let body = json!({ "source": source, "snapshot": false });
        let (status, job) = admin.send(reqwest::Method::POST, &path, body).await;
        assert_eq!(status, 202, "{job}");
        job["id"].as_i64().unwrap()
    }

    fn job(&self, id: i64) -> Value {
        let jobs = self.server.state.jobs.snapshot();
        json!(jobs.iter().find(|job| job.id == id))
    }

    async fn output(&self, id: i64) -> String {
        self.server.state.jobs.output(id).await.unwrap()
    }

    /// Asks for an update, runs the agent once, and says how it ended.
    async fn update(&self, source: &str) -> (Value, String) {
        let id = self.ask(source).await;
        let ran = self.machine.run(&["run"]).await;
        assert!(ran.status.success(), "{}", text(&ran));
        (self.job(id), self.output(id).await)
    }

    async fn until(&self, what: impl AsyncFn() -> bool) {
        for _ in 0..500 {
            if what().await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never happened");
    }
}

fn how(job: &Value) -> (&str, &str) {
    let text = |name: &str| job[name].as_str().unwrap_or_default();
    (text("outcome"), text("reason"))
}

#[tokio::test]
async fn update_is_told_while_it_runs() {
    let all = Installing::new(Machine::new()).await;
    let gate = "echo first; while [ ! -e \"$ROOT/go\" ]; do sleep 0.05; done; echo last
sed -i /big-thing/!d \"$ROOT/apt-upgrade\" \"$ROOT/apt-dist-upgrade\"";
    all.machine.write("upgrade", gate);
    let id = all.ask("apt").await;
    let work = async {
        all.until(async || all.output(id).await.contains("first"))
            .await;
        assert_eq!(all.job(id)["step"], "running");
        // Another run of the timer does nothing meanwhile.
        assert!(all.machine.run(&["run"]).await.status.success());
        all.machine.write("go", "");
    };
    let (ran, ()) = tokio::join!(all.machine.run(&["run"]), work);
    assert!(ran.status.success(), "{}", text(&ran));
    assert_eq!(how(&all.job(id)), ("ok", ""));
    let output = all.output(id).await;
    assert!(
        output.contains("first\n") && output.contains("last\n"),
        "{output}"
    );
    // The list is new at once.
    let (_, report) = all.server.state.agents.report((all.id, 102)).unwrap();
    assert_eq!(source(&report, "apt").items.len(), 1);
    for file in ["update", "result", "output"] {
        let file = format!("etc/rookery/agent/{file}");
        assert!(!all.machine.path(&file).exists(), "{file}");
    }
}

#[tokio::test]
async fn apt_keeps_the_configuration() {
    let machine = Machine::new();
    machine.write("etc/old.conf.dpkg-dist", "");
    let all = Installing::new(machine).await;
    let upgrade = all.machine.read("upgrade");
    let writes = "\necho > \"$ROOT/etc/new.conf.dpkg-dist\"; echo > \"$ROOT/etc/x.ucf-dist\"
touch -d 2020-01-01 \"$ROOT/etc/x.ucf-dist\"; echo \"front $DEBIAN_FRONTEND $NEEDRESTART_MODE\"
read -r line || echo no questions";
    all.machine.write("upgrade", &(upgrade + writes));
    let (job, output) = all.update("apt").await;
    assert_eq!(how(&job), ("warning", "files_kept"));
    let kept = json!(["/etc/new.conf.dpkg-dist", "/etc/x.ucf-dist"]);
    assert_eq!(job["update"]["kept"], kept);
    assert!(output.contains("front noninteractive l\nno questions\n"));
    let calls = all.machine.read("apt-calls");
    let real = |line: &&str| line.contains("upgrade") && !line.contains("-s");
    let real: Vec<_> = calls.lines().filter(real).collect();
    assert_eq!(real.len(), 1);
    for option in [
        "-y",
        "--with-new-pkgs upgrade",
        "--force-confdef",
        "--force-confold",
    ] {
        assert!(real[0].contains(option), "{}", real[0]);
    }
}

#[tokio::test]
async fn apt_is_verified() {
    let all = Installing::new(Machine::new()).await;
    let good = all.machine.read("upgrade");
    all.machine.write("upgrade", "echo nothing done");
    let (job, _) = all.update("apt").await;
    assert_eq!(how(&job), ("failed", "not_verified"));
    assert!(job["message"].as_str().unwrap().contains("bash"), "{job}");
    all.machine.write("dpkg-audit", "half installed: bash\n");
    all.machine.write("upgrade", &good);
    let (job, _) = all.update("apt").await;
    assert_eq!(how(&job), ("failed", "not_verified"));
    std::fs::remove_file(all.machine.path("dpkg-audit")).unwrap();
    all.machine.write("apt-upgrade", UPGRADE);
    all.machine.write("upgrade", &(good + "; exit 100"));
    assert_eq!(how(&all.update("apt").await.0), ("ok", ""));
}

#[tokio::test]
async fn pihole_is_verified() {
    let machine = Machine::new();
    machine.with_pihole(VERSIONS);
    let all = Installing::new(machine).await;
    let (job, _) = all.update("pihole").await;
    assert_eq!(how(&job), ("failed", "not_verified"));
    // It ends with an error, but the version is the new one. Meanwhile a newer one came out.
    let update = "echo \"$*\" >> \"$ROOT/pihole-calls\"
[ \"$1\" = -up ] || exit 0
sed -i 's/^CORE_VERSION=.*/CORE_VERSION=v6.2/; s/^GITHUB_CORE_VERSION=.*/GITHUB_CORE_VERSION=v6.3/' \
  \"$ROOT/etc/pihole/versions\"
exit 1";
    all.machine.program("pihole", update);
    assert_eq!(how(&all.update("pihole").await.0), ("ok", ""));
    assert!(all.machine.read("pihole-calls").contains("-up\n"));
}

const DNS: &str = "  sl  local\n   1: 00000000:0035 00000000:0000 07 0\n";

/// The source of the guide to guests: it works as it is written there.
#[tokio::test]
async fn source_of_the_guide() {
    let guide = include_str!("../../docs/updates-of-guests.md");
    let (_, script) = guide.split_once("```sh\n#!/bin/sh\n").unwrap();
    let (script, _) = script.split_once("```").unwrap();
    let machine = Machine::new();
    let folder = machine.path("opt/example-app");
    let script = script.replace("/opt/example-app", folder.to_str().unwrap());
    machine.write("opt/example-app/VERSION", "1.0\n");
    let file = "etc/rookery/sources.d/example-app";
    machine.write(file, &format!("#!/bin/sh\n{script}"));
    machine.allow("etc/rookery/sources.d", 0o755);
    machine.allow(file, 0o755);
    machine.program("systemctl", "exit 0");
    let all = Installing::new(machine).await;
    // The installation of the agent needs the real `curl`, and the source another one.
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|folder| folder.join("curl"))
        .find(|file| file.exists())
        .unwrap();
    all.machine.program(
        "curl",
        &format!(
            "case \"$*\" in\n*example.com*VERSION*) echo 1.1 ;;\n*example.com*) cat \"$ROOT/new.tar\" > \"$3\" ;;\n*) exec {} \"$@\" ;;\nesac",
            real.display()
        ),
    );
    all.machine.write("new/VERSION", "1.1\n");
    let made = std::process::Command::new("tar")
        .arg("-cf")
        .arg(all.machine.path("new.tar"))
        .arg("-C")
        .arg(all.machine.path("new"))
        .arg("VERSION")
        .status();
    assert!(made.unwrap().success());
    let (job, output) = all.update("example-app").await;
    assert_eq!(how(&job), ("ok", ""), "{job} {output}");
    assert_eq!(all.machine.read("opt/example-app/VERSION"), "1.1\n");
}

/// The agent keeps its own files to itself, but not what an update makes.
#[tokio::test]
async fn others_can_read_what_an_update_makes() {
    let machine = Machine::new();
    machine.write(
        "upgrade",
        "echo new > \"$ROOT/made\"\nsed -i /big-thing/!d \"$ROOT/apt-upgrade\" \"$ROOT/apt-dist-upgrade\"",
    );
    let all = Installing::new(machine).await;
    all.update("apt").await;
    let mode = |path: &str| {
        let file = all.machine.path(path);
        std::fs::metadata(file).unwrap().permissions().mode() & 0o777
    };
    assert_eq!(mode("made"), 0o644);
    assert_eq!(mode("etc/rookery/agent/key"), 0o600);
}

#[tokio::test]
async fn service_must_come_back() {
    let dns = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = dns.local_addr().unwrap().port();
    let answers = tokio::spawn(async move {
        let mut buffer = [0; 512];
        loop {
            let (size, from) = dns.recv_from(&mut buffer).await.unwrap();
            assert!(size > 12 && buffer[12..size].starts_with(b"\x09localhost\0"));
            buffer[2] |= 0x80;
            dns.send_to(&buffer[..size], from).await.unwrap();
        }
    });
    let machine = Machine::new();
    machine.write("dns-port", &port.to_string());
    machine.write("proc/net/udp", DNS);
    let all = Installing::new(machine).await;
    assert_eq!(how(&all.update("apt").await.0), ("ok", ""));
    // It comes back late.
    let good = all.machine.read("upgrade");
    let late = "\necho > \"$ROOT/proc/net/udp\"
(sleep 0.3; echo '   1: 00000000:0035 00000000:0000 07 0' > \"$ROOT/proc/net/udp\") &";
    all.machine.write("upgrade", &(good.clone() + late));
    assert_eq!(how(&all.update("apt").await.0), ("ok", ""));
    let gone = good.clone() + "\necho > \"$ROOT/proc/net/udp\"";
    all.machine.write("upgrade", &gone);
    let (job, _) = all.update("apt").await;
    assert_eq!(how(&job), ("failed", "service_missing"));
    // It listens and says nothing.
    all.machine.write("proc/net/udp", DNS);
    all.machine
        .write("upgrade", &(good + "; echo > \"$ROOT/stop\""));
    let id = all.ask("apt").await;
    let stop = async {
        all.until(async || all.machine.path("stop").exists()).await;
        answers.abort();
    };
    tokio::join!(all.machine.run(&["run"]), stop);
    assert_eq!(how(&all.job(id)), ("failed", "service_missing"));
}

#[tokio::test]
async fn never_twice() {
    let all = Installing::new(Machine::new()).await;
    all.machine.write(
        "upgrade",
        "echo begun >> \"$ROOT/begun\"; echo half; exec sleep 3",
    );
    let id = all.ask("apt").await;
    let begun = all.until(async || all.output(id).await.contains("half"));
    tokio::select! {
        _ = all.machine.run(&["run"]) => panic!("it ended"),
        () = begun => {}
    }
    assert_eq!(all.job(id)["step"], "running");
    // A program of the killed agent can hold the lock for a moment more.
    all.until(async || {
        let ran = all.machine.run(&["run"]).await;
        assert!(ran.status.success(), "{}", text(&ran));
        all.job(id)["step"] == "done"
    })
    .await;
    assert_eq!(how(&all.job(id)), ("unknown", "update_interrupted"));
    assert!(all.output(id).await.contains("half"));
    assert_eq!(all.machine.read("begun"), "begun\n");
}

/// The guest lost power before the number was on its disk.
#[tokio::test]
async fn empty_number_is_forgotten() {
    let all = Installing::new(Machine::new()).await;
    all.machine.write("etc/rookery/agent/update", "");
    let (job, _) = all.update("apt").await;
    assert_ne!(job["step"], "waiting_for_agent", "{job}");
}

#[tokio::test]
async fn result_waits_for_rookery() {
    let all = Installing::new(Machine::new()).await;
    let settings = "etc/rookery/agent/settings";
    let good = all.machine.read(settings);
    let away = format!("\nsed -i 's/^pin .*/pin AAAA/' \"$ROOT/{settings}\"");
    // The agent has read its settings already, so the address itself has to stop answering.
    all.machine
        .write("upgrade", &(all.machine.read("upgrade") + &away));
    all.machine.program(
        "curl",
        "! grep -q AAAA \"$ROOT/etc/rookery/agent/settings\" || exit 7\nexec /usr/bin/curl \"$@\"",
    );
    let id = all.ask("apt").await;
    let ran = all.machine.run(&["run"]).await;
    assert!(ran.status.success(), "{}", text(&ran));
    assert_eq!(all.job(id)["step"], "running");
    assert!(all.machine.path("etc/rookery/agent/result").exists());
    all.machine.run(&["run"]).await;
    assert!(all.machine.path("etc/rookery/agent/result").exists());
    all.machine.write(settings, &good);
    all.machine.run(&["run"]).await;
    assert_eq!(how(&all.job(id)), ("ok", ""));
    assert!(!all.machine.path("etc/rookery/agent/result").exists());
    drop(all.fake);
}

#[tokio::test]
async fn updates_not_allowed() {
    let machine = Machine::new();
    machine.with_pihole(VERSIONS);
    let all = Installing::new(machine).await;
    let settings = "etc/rookery/agent/settings";
    let allowed = all.machine.read(settings);
    // Rookery believes that it may. The guest decides.
    let no = allowed.replace("updates yes", "updates no");
    all.machine.write(settings, &no);
    let (job, _) = all.update("apt").await;
    assert_eq!(how(&job), ("failed", "not_allowed"));
    all.machine.write(settings, &allowed);
    all.machine.run(&["check"]).await;
    let special = VERSIONS.replacen("FTL_BRANCH=master", "FTL_BRANCH=development", 1);
    let id = all.ask("pihole").await;
    all.machine.write("etc/pihole/versions", &special);
    all.machine.run(&["run"]).await;
    assert_eq!(how(&all.job(id)), ("failed", "not_allowed"));
    let calls = all.machine.read("apt-calls");
    assert!(!calls.contains("--force-confold"));
    assert!(!all.machine.read("pihole-calls").contains("-up"));
}
