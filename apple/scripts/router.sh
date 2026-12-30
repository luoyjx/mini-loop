#!/bin/bash
# Run one loopback-only Router for the current Mac login. No LaunchAgent plist.
set -euo pipefail
umask 077
label=dev.miniloop.proactive.router
root="$(cd "$(dirname "$0")/../.." && pwd -P)"
entry="$root/proactive-router/service.mjs"
data="$HOME/Library/Application Support/dev.miniloop.proactive/Router"

loaded() {
    launchctl list "$label" >/dev/null 2>&1
}

owns_job() {
    launchctl list "$label" | grep -F "$entry" >/dev/null || {
        echo "The Router job belongs to another checkout." >&2
        exit 1
    }
}

ready() {
    node --input-type=module - "$data/connection.json" <<'NODE'
import { readFileSync } from 'node:fs'
try {
    const { url, token } = JSON.parse(readFileSync(process.argv[2]))
    if (url !== 'http://127.0.0.1:48762') process.exit(1)
    const response = await fetch(url + '/v1/workspace', {
        headers: { Authorization: 'Bearer ' + token },
        signal: AbortSignal.timeout(2000), redirect: 'error'
    })
    if (!response.ok || !(await response.json()).workspaceID) process.exit(1)
    console.log('Router ready on this Mac. Open Window → Connect to Router… → This Mac.')
} catch { process.exit(1) }
NODE
}

case "$*" in
    stop)
        if loaded; then
            owns_job
            launchctl remove "$label"
        fi
        echo "Stopped the login-session Router. Saved chats stay on this Mac."
        ;;
    start|status)
        if ! loaded; then
            if [[ "$1" = status ]]; then
                echo "The login-session Router is stopped."
                exit 1
            fi
            cd "$root"
            # Node 22.12 still gates the built-in SQLite module behind a flag.
            args=("$(command -v node)")
            if ! node -e 'require("node:sqlite")' >/dev/null 2>&1; then
                args+=(--experimental-sqlite)
            fi
            "${args[@]}" --input-type=module - "$data" <<'NODE'
import { privateDirectory } from './proactive-router/store.mjs'
privateDirectory(process.argv[2])
NODE
            launchctl submit -l "$label" -o "$data/service.log" -e "$data/service-error.log" \
                -- "${args[@]}" "$entry"
        fi
        owns_job
        # In an on-demand-only GUI session, submit may leave the first spawn pending.
        if [[ "$1" = start ]]; then
            launchctl kickstart "gui/$(id -u)/$label"
        fi
        for attempt in 1 2 3 4 5; do
            if ready; then exit 0; fi
            sleep 0.3
        done
        echo "Router unavailable. Check $data/service-error.log" >&2
        exit 1
        ;;
    *)
        echo "Usage: $0 start|status|stop" >&2
        exit 2
        ;;
esac
