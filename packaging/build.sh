#!/usr/bin/env bash
# Builds the files of a release into dist/.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v cargo-deb >/dev/null || cargo install cargo-deb --version 3.8.0 --locked
npm --prefix web ci
npm --prefix web run build
rm -rf dist
mkdir dist
cargo deb -p rookery --locked --output dist/
version=$(dpkg-deb -f dist/*.deb Version)
tar -czf "dist/rookery_${version%-*}_linux_x86_64.tar.gz" --owner=0 --group=0 \
    LICENSE THIRD-PARTY-NOTICES.md -C target/release rookery
(cd dist && sha256sum -- * > SHA256SUMS)
