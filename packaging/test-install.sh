#!/usr/bin/env bash
# Installs the package in a container that runs systemd, then uses the service.
# Usage: packaging/test-install.sh PACKAGE.deb [IMAGE]
set -euo pipefail

package=$(realpath "$1")
image=${2:-debian:13}
name=rookery-install-test-$$

cleanup() { docker rm -f "$name" >/dev/null 2>&1 || true; }
trap cleanup EXIT

fail() {
    echo "FAIL: $1" >&2
    docker exec "$name" journalctl -u rookery --no-pager >&2 || true
    exit 1
}
inside() { docker exec "$name" "$@"; }
health() { inside curl -ksf --retry 20 --retry-delay 1 --retry-all-errors https://127.0.0.1:8443/api/health >/dev/null; }

docker build -q --network host -t rookery-install-test \
    --build-arg "IMAGE=$image" --build-arg http_proxy --build-arg https_proxy - <<'DOCKERFILE' >/dev/null
ARG IMAGE
FROM $IMAGE
RUN apt-get update -q && apt-get install -qy --no-install-recommends systemd curl procps util-linux
# Docker's images forbid packages to start services. A real system does not.
RUN rm -f /usr/sbin/policy-rc.d
CMD ["/lib/systemd/systemd"]
DOCKERFILE

docker run -d --name "$name" --privileged --cgroupns private --tmpfs /run rookery-install-test >/dev/null
docker cp -q "$package" "$name:/root/rookery.deb"
for _ in $(seq 30); do
    inside systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && break
    sleep 1
done

inside dpkg -i /root/rookery.deb
health || fail "the service does not answer after the installation"
api() { inside curl -ks -o /dev/null -w '%{http_code}' https://127.0.0.1:8006/api2/json/version; }
[ "$(api)" = 401 ] || fail "the API does not answer on its port"
inside systemctl is-enabled -q rookery || fail "the service does not start at boot"
inside journalctl -u rookery --no-pager | grep -q "enter this code" || fail "no setup code in the log"
[ "$(inside stat -c '%U %a' /var/lib/rookery)" = "rookery 700" ] || fail "wrong owner or mode of the data"
[ "$(inside ps -o user= -C rookery)" = rookery ] || fail "the service does not run as rookery"

inside runuser -u rookery -- rookery reset-password >/dev/null || fail "reset-password does not work"
inside systemctl restart rookery
health || fail "the service does not answer after a restart"

# An upgrade keeps the configuration and the data.
inside sed -i 's/^#* *listen = .*/listen = "0.0.0.0:8443" # mine/' /etc/rookery/config.toml
key=$(inside sha256sum /var/lib/rookery/rookery.key)
inside dpkg -i /root/rookery.deb >/dev/null
inside grep -q "# mine" /etc/rookery/config.toml || fail "the upgrade changed the configuration"
[ "$(inside sha256sum /var/lib/rookery/rookery.key)" = "$key" ] || fail "the upgrade changed the data"
health || fail "the service does not answer after an upgrade"

inside systemctl show rookery -p MemoryCurrent

# The guide's steps for another data folder.
inside sh -ec '
    systemctl stop rookery
    install -d -o rookery -g rookery -m 700 /srv/rookery
    cp -a /var/lib/rookery/. /srv/rookery/
    echo "data_dir = \"/srv/rookery\"" >> /etc/rookery/config.toml
    mkdir -p /etc/systemd/system/rookery.service.d
    printf "[Service]\nReadWritePaths=/srv/rookery\n" > /etc/systemd/system/rookery.service.d/override.conf
    systemctl daemon-reload
    rm /var/lib/rookery/rookery.db
    systemctl start rookery'
health || fail "the service does not answer with another data folder"
inside test ! -e /var/lib/rookery/rookery.db || fail "the service ignores the other data folder"
inside cp -a /srv/rookery/rookery.db /var/lib/rookery/

inside dpkg -r rookery >/dev/null
inside test -f /var/lib/rookery/rookery.db || fail "removing the package deleted the data"
inside dpkg -P rookery >/dev/null
inside test ! -e /var/lib/rookery || fail "purging the package kept the data"
echo "PASS"
