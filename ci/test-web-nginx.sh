#!/usr/bin/env bash
# Contract test for the web container's nginx config
# (web/iskworks-web/nginx.conf), run in the image it ships in.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
web_dir="$repo_root/web/iskworks-web"
image="$(sed -n 's/^FROM .*\/\(nginx:[^ ]*\) AS runtime$/\1/p' "$web_dir/Dockerfile")"
[[ -n "$image" ]] || { printf 'no nginx runtime image in the web Dockerfile\n' >&2; exit 1; }

work_dir="$(mktemp -d)"
container=""
cleanup() {
  [[ -z "$container" ]] || docker rm -f "$container" >/dev/null
  rm -rf "$work_dir"
}
trap cleanup EXIT

printf 'the app' >"$work_dir/index.html"
chmod -R a+rX "$work_dir"
container="$(docker run -d -p 127.0.0.1::80 \
  -v "$web_dir/nginx.conf:/etc/nginx/conf.d/default.conf:ro" \
  -v "$work_dir:/usr/share/nginx/html:ro" "$image")"
base="http://$(docker port "$container" 80/tcp | head -n 1)"
curl -sf --retry 20 --retry-delay 1 --retry-all-errors -o /dev/null "$base/"

failed=0
expect_status() {
  local expected="$1" path="$2" actual
  actual="$(curl -s -o /dev/null -w '%{http_code}' "$base$path")"
  if [[ "$actual" != "$expected" ]]; then
    printf '%s: expected %s, got %s\n' "$path" "$expected" "$actual" >&2
    failed=1
  fi
}

# Client-side routes load the app.
expect_status 200 /settings/agent-access
expect_status 200 /assets

# MCP clients look here for an OAuth server after a 401. The app's HTML with a
# 200 would read as a broken one.
expect_status 404 /.well-known/oauth-protected-resource
expect_status 404 /.well-known/oauth-protected-resource/api/mcp
expect_status 404 /.well-known/oauth-authorization-server
expect_status 404 /.well-known/openid-configuration

[[ "$failed" == 0 ]] || exit 1
printf 'web nginx contract: PASS\n'
