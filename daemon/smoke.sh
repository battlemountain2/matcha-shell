#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
export TMPDIR="$PWD" CARGO_NET_OFFLINE=true
"$HOME/.cargo/bin/cargo" build --offline
unset MATCHA_SOCKET
XDG_RUNTIME_DIR=$(mktemp -d "$PWD/target/smoke.XXXXXXXX")
export XDG_RUNTIME_DIR
target/debug/matcha-daemon &
pid=$!
cleanup() {
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -rf -- "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT
msg() { target/debug/matcha-shell msg "$@"; }
expect() {
    local want=$1 actual
    shift
    actual=$(msg "$@")
    if [[ "$actual" != "$want" ]]; then
        printf 'Expected <%s>, got <%s> for %s\n' "$want" "$actual" "$*" >&2
        exit 1
    fi
}
for ((i=0; i<100; i++)); do
    if msg ping >/dev/null 2>&1; then break; fi
    kill -0 "$pid"
    sleep .03
done
expect pong ping
status=$(msg status)
[[ "$status" == *'protocol=1 revision=0 panel=none panels=0 launcher=0'* ]]
[[ "$status" == *'dock=1 clipboard=0 notifications=0'* ]]
expect shown launcher toggle
expect 4 calculator query 2 x 2
expect 1 clipboard add hello world
expect '1 unpinned hello world' clipboard list
expect 1 clipboard pin 1
expect 1 clipboard clear
expect '1 pinned hello world' clipboard list
expect 1 notifications post hello world
expect 'delegated=matcha-lock executed=false' lock
commands=$(msg commands list)
[[ "$commands" == *$'commands\tlist\tList actions\tMod+K'* ]]
[[ "$commands" == *$'launcher\ttoggle|show|hide|status\tControl launcher\tMod+Space'* ]]
expect shown control-center show
expect hidden launcher status
expect 'tile=wifi state=off' control-center tile wifi off
expect 'dnd=on' notifications dnd on
cleanup
trap - EXIT
echo PASS
