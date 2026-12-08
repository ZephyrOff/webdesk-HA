#!/bin/sh
# Copy the shared reverse proxy from the webdesk project (this repo lives in webdesk/add-on).
# Usage: tools/sync-proxy.sh [path-to-webdesk]   (default: the parent directory)
set -eu
SRC="${1:-$(dirname "$0")/../..}"
DST="$(dirname "$0")/../webdesk-browser/app/src"
for f in proxy.rs proxy_shim.js; do
  cp "$SRC/src/$f" "$DST/$f"
  echo "synced $f"
done
