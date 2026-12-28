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
  /nodes/realname/storage) echo '[{"storage":"local","type":"dir","active":1,"enabled":1,"shared":0,"used":10,"total":100,"content":"iso,vztmpl"},{"storage":"secretstore","type":"nfs","active":1,"enabled":1,"shared":1,"used":20,"total":200}]' ;;
  /nodes/realname/storage/local/content)
    if [[ $* == *"--content iso"* ]]; then echo '[{"volid":"local:iso/secret.iso","content":"iso","format":"iso","size":700,"ctime":1799000000}]'
    else echo '[{"volid":"local:vztmpl/secret.tar.zst","content":"vztmpl","format":"tzst","size":100,"ctime":1799000000,"notes":"secret"}]'; fi ;;
  /nodes/realname/network) [[ $* == *"--type any_bridge"* ]] || exit 1; echo '[{"iface":"secretbridge","type":"bridge","active":1,"bridge_vlan_aware":1,"comments":"secret text","address":"10.9.8.7","bridge_ports":"secretport"}]' ;;
  /nodes/realname/aplinfo) echo '[{"template":"debian-13-standard_13.1-2_amd64.tar.zst","os":"debian-13","section":"system","type":"lxc","headline":"Debian 13","maintainer":"secret"}]' ;;
  /nodes/realname/rrddata) [[ $* == *"--timeframe hour"* ]] || exit 1; echo '[{"time":1800000000,"cpu":0.25,"netin":1500.5},{"time":1800000060}]' ;;
  /nodes/realname/tasks) echo '[{"upid":"UPID:realname:000A:0001:6B49D200:qmstart:101:secretuser@pam:","node":"realname","pid":10,"pstart":1,"starttime":1800000000,"endtime":1800000005,"type":"qmstart","id":"101","user":"secretuser@pam","status":"OK"},{"upid":"UPID:realname:000B:0002:6B49D201:imgcopy:secretimage:secretuser@pam!secrettoken:","node":"realname","pid":11,"pstart":2,"starttime":1800000001,"endtime":1800000006,"type":"imgcopy","id":"secretimage","user":"secretuser@pam","tokenid":"secrettoken","status":"cannot open secretimage"}]' ;;
  /nodes/realname/journal)
    if [[ $* == *--structured* ]]; then
      [[ ${OLD_NODE:-} ]] && { echo "Unknown option: structured" >&2; exit 255; }
      echo '[{"ty":"cursor","c":"secretcursor"},{"ty":"host","h":"realname"},{"t":1800000000000000,"id":"secretservice","pid":7,"p":3,"msg":"secret message"},{"ty":"reboot","t":1800000001000000},{"ty":"cursor","c":"secretcursor"}]'
    else
      echo '["secretcursor","Dec 23 22:14:05 realname secretservice[7]: secret message","-- Reboot --","secretcursor"]'
    fi ;;
  /nodes/realname/apt/update) echo '[{"Package":"bash","Title":"secret title","Description":"secret text","OldVersion":"5.2-1","Version":"5.2-2","Origin":"Debian","Arch":"amd64"}]' ;;
  /nodes/realname/apt/versions) echo '[{"Package":"proxmox-ve","Title":"secret title","OldVersion":"9.1.0","Version":"9.1.0","Origin":"Proxmox","CurrentState":"Installed","RunningKernel":"6.17.2-1-pve"}]' ;;
  /nodes/realname/status) echo '{"uptime":120,"pveversion":"pve-manager/9.1.2/abc","loadavg":["0.10","0.20","0.30"],"cpuinfo":{"cpus":4,"model":"Secret CPU"},"future-field":"10.9.8.7"}' ;;
  /nodes/realname/qemu) echo '[{"vmid":101,"name":"secretvm","status":"running","tags":"secrettag","uptime":5}]' ;;
  /nodes/realname/lxc) echo '[{"vmid":"100","name":"secretoff","status":"stopped","type":"lxc"},{"vmid":"102","name":"secretct","status":"running","type":"lxc","tags":"secrettag","net0":"hwaddr=BC:24:11:AA:BB:CC"}]' ;;
  /nodes/realname/lxc/102/config) echo '{"arch":"amd64","ostype":"debian","cores":2,"digest":"secretdigest","hostname":"secretct","description":"secret note","tags":"secrettag","net0":"name=eth0,bridge=secretbridge,hwaddr=BC:24:11:AA:BB:CC,ip=10.9.8.20/24,gw=10.9.8.1,type=veth","net1":"name=secretcard,bridge=vmbr1,hwaddr=BC:24:11:AA:BB:DD,ip=dhcp","rootfs":"secretstore:vm-102-disk-0,size=8G","lxc":[["lxc.secret","secret value"]]}' ;;
  /nodes/realname/lxc/102/pending) echo '[{"key":"memory","value":512,"pending":1024},{"key":"hostname","value":"secretct"},{"key":"net0","value":"name=eth0,hwaddr=BC:24:11:AA:BB:CC"}]' ;;
  /nodes/realname/lxc/102/interfaces) [[ ${OLD_NODE:-} ]] && exit 255; echo '[{"name":"lo","hardware-address":"00:00:00:00:00:00","ip-addresses":[{"ip-address":"127.0.0.1","ip-address-type":"inet","prefix":8}]},{"name":"eth0","hwaddr":"bc:24:11:aa:bb:cc","hardware-address":"bc:24:11:aa:bb:cc","inet":"10.9.8.20/24","ip-addresses":[{"ip-address":"10.9.8.20","ip-address-type":"inet","prefix":24},{"ip-address":"fe80::be24:11ff","ip-address-type":"inet6","prefix":64},{"ip-address":"2a01:secret::1","ip-address-type":"inet6","prefix":64}]}]' ;;
  /nodes/realname/lxc/102/snapshot|/nodes/realname/qemu/101/snapshot) echo '[{"name":"secretsnap","description":"secret text","snaptime":1799990000},{"name":"secretsnap2","parent":"secretsnap","snaptime":1799990001},{"name":"current","parent":"secretsnap2","description":"You are here!","running":1}]' ;;
  /nodes/realname/qemu/101/config) echo '{"agent":"1","cores":4,"memory":"2048","name":"secretvm","ciuser":"secretuser","sshkeys":"ssh-ed25519%20secretkey","net0":"virtio=BC:24:11:AA:BB:EE,bridge=vmbr0","ipconfig0":"ip=10.9.8.21/24,gw=10.9.8.1","smbios1":"uuid=secret-uuid","vga":"serial0"}' ;;
  /nodes/realname/qemu/101/pending) echo '[{"key":"cores","value":4}]' ;;
  /nodes/realname/qemu/101/agent/network-get-interfaces) echo '{"result":[{"name":"eth0","hardware-address":"bc:24:11:aa:bb:ee","ip-addresses":[{"ip-address":"10.9.8.21","ip-address-type":"ipv4","prefix":24}]}]}' ;;
  /nodes/realname/tasks/UPID:*/status) echo '{"upid":"UPID:realname:000A:0001:6B49D200:qmstart:101:secretuser@pam:","node":"realname","pid":10,"pstart":1,"starttime":1800000000,"type":"qmstart","id":"101","user":"secretuser@pam","status":"stopped","exitstatus":"OK"}' ;;
  /nodes/realname/tasks/UPID:*/log) echo '[{"n":1,"t":"secret line"},{"n":2,"t":"TASK OK"}]' ;;
  /access/permissions) echo '{"/":{"Sys.Audit":1},"/nodes/realname":{"Sys.PowerMgmt":1},"/vms/101":{"VM.Audit":0},"/storage/secretstore":{"Datastore.Audit":1}}' ;;
  *) echo "unexpected call: $*" >&2; exit 1 ;;
esac
FAKE
chmod +x "$work/bin/pvesh"

cd "$work"
PATH="$work/bin:$PATH" perl "$here/record-fixtures.pl"

if grep -rniE 'realname|10\.9\.8\.7|secret|BC:24:11|be24|2a01|DE:AD|abc123' fixtures; then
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
expect storage.json '"storage" : "local"'
expect storage.json '"storage" : "storage-1"'
expect storage.json '"content" : "iso,vztmpl"'
expect storage-content-iso.json '"volid" : "local:iso/image-1.iso"'
expect storage-content-vztmpl.json '"volid" : "local:vztmpl/template-1.tar.zst"'
expect network-bridges.json '"iface" : "vmbr0"'
expect network-bridges.json '"bridge_vlan_aware" : 1'
expect aplinfo.json '"os" : "debian-13"'
expect rrddata-hour.json '"cpu" : 0.25'
expect tasks.json '"user" : "user@pve"'
expect tasks.json '"upid" : "UPID:node-a:0000000A:00000001:6B49D200:qmstart:101:user@pve:"'
expect tasks.json '"status" : "OK"'
expect tasks.json '"status" : "redacted"'
expect journal.json '"Dec 23 22:14:05 node-a service[1]: message"'
expect journal.json '"-- Reboot --"'
expect journal-structured.json '"msg" : "message"'
expect journal-structured.json '"p" : 3'
expect journal-structured.json '"ty" : "reboot"'
expect apt-update.json '"OldVersion" : "5.2-1"'
expect lxc-config.json 'name=eth0,bridge=vmbr0,hwaddr=02:00:00:00:00:01,ip=192.0.2.21/24,gw=192.0.2.22,type=veth'
expect lxc-config.json 'ip=dhcp'
expect lxc-config.json '"cores" : 2'
expect lxc-pending.json '"pending" : 1024'
expect lxc-interfaces.json '"hardware-address" : "02:00:00:00:00:01"'
expect lxc-interfaces.json '"ip-address" : "192.0.2.21"'
expect lxc-interfaces.json '"ip-address" : "127.0.0.1"'
expect lxc-interfaces.json '"ip-address" : "fe80::1"'
expect lxc-snapshots.json '"parent" : "snapshot-2"'
expect lxc-snapshots.json '"name" : "current"'
expect qemu-config.json '"vga" : "serial0"'
expect qemu-config.json '"memory" : "2048"'
expect qemu-config.json 'virtio=02:00:00:00:00:'
expect agent-interfaces.json '"hardware-address" : "02:00:00:00:00:'
expect task-status.json '"exitstatus" : "OK"'
expect task-log.json '"t" : "line 1"'
expect task-log.json '"t" : "TASK OK"'
expect apt-versions.json '"RunningKernel" : "6.17.2-1-pve"'

mkdir old && (cd old && PATH="$work/bin:$PATH" OLD_NODE=1 perl "$here/record-fixtures.pl" >/dev/null)
[[ -e old/fixtures/journal.json && ! -e old/fixtures/journal-structured.json && ! -e old/fixtures/lxc-interfaces.json ]] || { echo "FAIL: a node that lacks some answers" >&2; exit 1; }

if PATH="$work/bin:$PATH" perl "$here/record-fixtures.pl" 2>/dev/null; then
  echo "FAIL: an existing folder was overwritten" >&2
  exit 1
fi
echo "PASS"
