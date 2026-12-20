#!/bin/sh
# Append the plugin tests to a disposable copy of OpenIDEA's host fixture.
set -eu
export GO_ENDPOINTS_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$GO_ENDPOINTS_ROOT/plugin.toml")
export GO_ENDPOINTS_ARCHIVE="${GO_ENDPOINTS_ARCHIVE:-$GO_ENDPOINTS_ROOT/dist/unsigned/norosaroyan.go-endpoints-$version.oiplugin}"
cd "${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to an OpenIDEA v0.1.61 checkout}"
test "$(git rev-parse HEAD)" = 2ecabf4af72cdefcf5dbc08b31f436fc262ad26e
target=crates/ide-host/tests/go_endpoints_local.rs
set -C
git show HEAD:crates/ide-host/tests/plugins.rs > "$target"
trap 'rm -f "$target"' EXIT
cat "$GO_ENDPOINTS_ROOT/tests/sdk/endpoints.rs" >> "$target"
cargo test --locked -p ide-host --test go_endpoints_local go_endpoints_package --quiet -- --nocapture
