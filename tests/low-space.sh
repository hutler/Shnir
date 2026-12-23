#!/bin/sh
# Docker only. The caller supplies an empty capacity-limited tmpfs mounted at /small.
set -eu
test "$(stat -f -c %T /small)" = tmpfs
test "$(df -Pk /small | awk 'END {print $2}')" -le 131072
cd /small
for n in 1 2; do
  dir=/small/data-$n
  shnir() { /opt/bin/shnir --json --data-dir "$dir" "$@"; }
  shnir init >/dev/null
  if shnir doctor >status.json; then exit 1; fi
  grep -q '"storage_full"' status.json
  /opt/bin/shnir --json --data-dir "$dir" serve --listen 127.0.0.1:7444 &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true' EXIT
  admin() { shnir --token-file "$dir/admin.token" "$@"; }
  for retry in 1 2 3 4 5; do
    if admin whoami >/dev/null 2>&1; then break; fi
    sleep 1
  done
  admin projects create tide QA >/dev/null
  admin token issue tide ci ingest --out "$dir/ci.token" >/dev/null
  if shnir --token-file "$dir/ci.token" send tide /opt/event.json >status.json; then exit 1; fi
  grep -q '"storage_full"' status.json
  admin server-status | grep -q '"rejected_storage_full":1'
  kill "$pid"
  wait "$pid" || true
  trap - EXIT
  echo "Capacity-limited volume $n: doctor and ingest refused with storage_full"
done
