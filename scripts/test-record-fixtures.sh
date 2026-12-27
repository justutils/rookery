#!/usr/bin/env bash
# Checks that record-fixtures.pl never writes private values.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"

cat > "$work/bin/pvesh" <<'FAKE'
#!/usr/bin/env bash
[[ $1 == get ]] || exit 1
case $2 in
  /version) echo '{"version":"9.1.2","release":"9.1","repoid":"abc123"}' ;;
  /cluster/status) echo '[{"type":"node","id":"node/realname","name":"realname","ip":"10.9.8.7","local":1,"online":1,"nodeid":0,"level":""}]' ;;
  /nodes) echo '[{"node":"realname","id":"node/realname","type":"node","status":"online","uptime":120,"maxmem":8000,"ssl_fingerprint":"DE:AD:BE:EF"}]' ;;
  /nodes/realname/status) echo '{"uptime":120,"pveversion":"pve-manager/9.1.2/abc","loadavg":["0.10","0.20","0.30"],"cpuinfo":{"cpus":4,"model":"Secret CPU"},"future-field":"10.9.8.7"}' ;;
  /nodes/realname/qemu) echo '[{"vmid":101,"name":"secretvm","status":"running","tags":"secrettag","uptime":5,"template":1}]' ;;
  /nodes/realname/lxc) echo '[{"vmid":"102","name":"secretct","status":"stopped","type":"lxc","tags":"secrettag","net0":"hwaddr=BC:24:11:AA:BB:CC"}]' ;;
  /access/permissions) echo '{"/":{"Sys.Audit":1},"/nodes/realname":{"Sys.PowerMgmt":1},"/vms/101":{"VM.Audit":0},"/storage/secretstore":{"Datastore.Audit":1}}' ;;
  *) echo "unexpected call: $*" >&2; exit 1 ;;
esac
FAKE
chmod +x "$work/bin/pvesh"

cd "$work"
PATH="$work/bin:$PATH" perl "$here/record-fixtures.pl"

if grep -rniE 'realname|10\.9\.8\.7|secret|BC:24:11|DE:AD|abc123' fixtures; then
  echo "FAIL: private values in the output" >&2
  exit 1
fi

expect() { # file, text
  grep -qF -- "$2" "fixtures/$1" || { echo "FAIL: $1 lacks $2" >&2; cat "fixtures/$1" >&2; exit 1; }
}
expect version.json '"version" : "9.1.2"'
expect cluster-status.json '"name" : "node-a"'
expect cluster-status.json '"ip" : "192.0.2.10"'
expect nodes.json '"id" : "node/node-a"'
expect node-status.json '"uptime" : 120'
expect qemu.json '"name" : "guest-101"'
expect qemu.json '"status" : "running"'
expect lxc.json '"name" : "guest-102"'
expect lxc.json '"vmid" : "102"'
expect permissions.json '"/nodes/node-a"'

if PATH="$work/bin:$PATH" perl "$here/record-fixtures.pl" 2>/dev/null; then
  echo "FAIL: an existing folder was overwritten" >&2
  exit 1
fi
echo "PASS"
