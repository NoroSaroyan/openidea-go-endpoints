#!/bin/sh
set -eu
export GO_ENDPOINTS_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to an OpenIDEA v0.1.61 checkout}"
target=src/features/plugins/__tests__/goEndpointsLocal.test.tsx
set -C
cat "$GO_ENDPOINTS_ROOT/tests/sdk/sidebar.test.tsx" > "$target"
trap 'rm -f "$target"' EXIT
node_modules/.bin/vitest run "$target"
