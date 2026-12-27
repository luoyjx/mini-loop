#!/bin/sh
# Linux: run natively, including real Git and Python when installed.
# macOS: --build-only cross-compiles. --image NAME uses a trusted, local
# Docker image with /bin/sh, without pulling, networking or mounting sources.
set -eu
cd "$(dirname "$0")/.."
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1
export PATH="$HOME/.cargo/bin:$PATH"
unset ML_CONFINE_TEST_STAGE ML_TEST_DETACHED CANCEL ML_CONFINE
case "$#:${1:-}" in
    0:) mode=native ;;
    1:--build-only) mode=build ;;
    2:--image) mode=docker; image=$2 ;;
    *) echo "usage: $0 [--build-only | --image LOCAL_NAME]" >&2; exit 64 ;;
esac

system=$(uname -s)
case "$system:$mode" in
    Linux:native) ;;
    Darwin:native)
        echo "Linux required. Use --build-only or --image LOCAL_NAME on macOS." >&2
        exit 69 ;;
    *:docker|*:build)
        case "$(uname -m)" in
            arm64|aarch64)
                export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
                export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
                export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C linker-flavor=ld.lld -C target-feature=+crt-static" ;;
            x86_64)
                export CARGO_BUILD_TARGET=x86_64-unknown-linux-musl
                export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
                export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C linker-flavor=ld.lld -C target-feature=+crt-static" ;;
            *) echo "Unsupported Linux target" >&2; exit 69 ;;
        esac ;;
    *) echo "Linux required" >&2; exit 69 ;;
esac

echo "ml-confine target: ${CARGO_BUILD_TARGET:-native}"
if [ "$mode" = build ]; then
    exec nice -n 10 cargo test --offline --locked -p ml-confine --no-run
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM HUP
mkdir "$tmp/bin"
nice -n 10 cargo test --offline --locked -p ml-confine --no-run --message-format=json-render-diagnostics > "$tmp/build"
# Select this invocation's executables even if stale build artifacts are present.
python3 - "$tmp" <<'PY'
import json
from pathlib import Path
import shutil
import sys

temp = Path(sys.argv[1])
for row in (temp / "build").read_text().splitlines():
    artifact = json.loads(row)
    if artifact["reason"] != "compiler-artifact" or not artifact.get("executable"):
        continue
    target = artifact["target"]["name"]
    if target in ("ml-confine", "linux"):
        if target == "ml-confine" and artifact["profile"]["test"]:
            target = "unit"
        shutil.copy(artifact["executable"], temp / "bin" / target)
for program in ("ml-confine", "unit", "linux"):
    (temp / "bin" / program).chmod(0o755)
PY

# The compiled tests also check the filesystem operations of a linked worktree
# and the stream-socket wakeup used by asyncio. Exercise the actual programs if
# they are present, separately from those assertions.
cat > "$tmp/bin/check" <<'CHECK'
#!/bin/sh
set -eu
dir=$(dirname "$0")
export ML_CONFINE="$dir/ml-confine" RUST_TEST_THREADS=1
uname -srm
id
"$dir/unit"
"$dir/linux"
work=$(mktemp -d /tmp/ml-confine-XXXXXXXX)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' INT TERM HUP
export HOME="$work/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
mkdir "$HOME" "$work/project"
cd "$work/project"
# Never give a test command an inherited regular output file, even when the
# entire acceptance script has been redirected to a log.
run_confined() {
    output=$("$ML_CONFINE" --policy "$policy" -- "$@" </dev/null 2>&1) || {
        printf '%s\n' "$output" >&2
        exit 1
    }
}
if command -v python3 >/dev/null; then
    policy='{"version":1,"writable_roots":[],"unreadable_roots":[],"allow_network":false}'
    run_confined python3 -I -B -c 'import asyncio, time; asyncio.run(asyncio.to_thread(time.sleep, 0))'
    echo "Python asyncio passed"
else
    echo "SKIP real asyncio (no python3)"
fi
if command -v git >/dev/null; then
    export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
    export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
    git init -q
    git commit -qm initial --allow-empty
    git worktree add -q --detach "$work/linked" HEAD
    cd "$work/linked"
    policy=$(printf '{"version":1,"writable_roots":["%s/linked","%s/project/.git"],"unreadable_roots":[],"allow_network":false}' "$work" "$work")
    run_confined /bin/sh -ec 'echo new > file; git add file; git commit -qm confined'
    test "$(git show HEAD:file)" = new
    echo "Git worktree passed"
else
    echo "SKIP real git commit (no git)"
fi
CHECK

if [ "$mode" = native ]; then
    execdir=$(cd "$tmp/bin" && pwd -P)
    env -i PATH="$PATH" HOME="$tmp" nice -n 10 /bin/sh "$execdir/check"
    exit 0
fi

# Opt-in disposable Linux environment. The default container profile is checked
# separately for a clean refusal. Only the compiled executables and tests cross
# the boundary. A local image may lack Git or Python.
docker image inspect "$image" >/dev/null
run_container() {
    docker run --rm --pull=never --network none --memory 1g --cpus 2 --pids-limit 512 \
        --mount "type=bind,source=$tmp/bin,target=/t,readonly" \
        --tmpfs /tmp:rw,exec,mode=1777 --entrypoint /bin/sh "$@"
}
run_container --user 1000:1000 "$image" -c '
    /t/ml-confine --check
    code=$?
    if [ "$code" = 0 ]; then
        echo "SKIP strict refusal (host permits confinement with the default container profile)"
        exit 0
    fi
    test "$code" = 69 || exit 1
    /t/ml-confine --policy "$1" -- /bin/sh -c "touch /tmp/ran"
    test "$?" = 69 && test ! -e /tmp/ran
' sh '{"version":1,"writable_roots":[],"unreadable_roots":[],"allow_network":false}'
for user in 1000:1000 0:0; do
    run_container --user "$user" --security-opt seccomp=unconfined \
        --security-opt apparmor=unconfined --security-opt systempaths=unconfined \
        "$image" /t/check
done
