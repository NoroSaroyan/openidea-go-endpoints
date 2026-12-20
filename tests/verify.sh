#!/bin/sh
# Local release checks using a disposable OpenIDEA checkout.
set -eu
cd "$(dirname "$0")/.."
: "${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to an OpenIDEA v0.1.61 checkout}"
cli="$OPENIDEA_SOURCE/target/debug/openidea-plugin"
test -x "$cli"
test "$(git -C "$OPENIDEA_SOURCE" rev-parse HEAD)" = 2ecabf4af72cdefcf5dbc08b31f436fc262ad26e
version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
test "$version" = "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)"
mkdir -p dist/unsigned
export GO_ENDPOINTS_ARCHIVE="$PWD/dist/unsigned/norosaroyan.go-endpoints-$version.oiplugin"
export GOWORK=off
set -x
cargo fmt --all --check
rustfmt --edition 2024 --check tests/sdk/endpoints.rs
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
test -z "$(gofmt -l examples/bookshop tests/routers)"
go -C examples/bookshop vet ./...
go -C examples/bookshop test -race -count=1 ./...
go -C tests/routers vet -tags=integration ./...
go -C tests/routers test -tags=integration -race -count=1 ./...
RUSTFLAGS="--remap-path-prefix=$HOME=/home/builder" "$cli" build .
"$cli" pack . --out "$GO_ENDPOINTS_ARCHIVE"
"$cli" check "$GO_ENDPOINTS_ARCHIVE"
RUSTUP_TOOLCHAIN="${OPENIDEA_RUST_TOOLCHAIN:-1.98.0}" sh tests/host.sh
if [ "${GO_ENDPOINTS_UI:-0}" = 1 ]; then
    sh tests/menu.sh
    node tests/ui.cjs
fi
(cd dist/unsigned && shasum -a 256 "${GO_ENDPOINTS_ARCHIVE##*/}" > "${GO_ENDPOINTS_ARCHIVE##*/}.sha256")
