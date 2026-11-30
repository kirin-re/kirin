#!/bin/sh
# Start Kirin in a private fakeland session, isolated from the user's
# preferences, saved layout, recent files and caches.
#
#   agents/tools/fakeland_session.sh DIR [--size WxH] [--app PATH] [-- KIRIN_ARGS...]
#
# DIR holds the session's config/cache/data/state directories, serve.log and
# the control socket ctl.sock. Drive it with:
#
#   $FAKELAND ctl --socket DIR/ctl.sock shot DIR/shot.png
#   $FAKELAND ctl --socket DIR/ctl.sock click 100 200
#   $FAKELAND ctl --socket DIR/ctl.sock stop
#
# FAKELAND defaults to target/tools/fakeland/target/release/fakeland, built from
# https://github.com/zortax/fakeland (see agents/docs/polish-audit.md).
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
dir=${1:?usage: $0 DIR [--size WxH] [--app PATH] [-- KIRIN_ARGS...]}
shift
size=1600x1000
app=$root/target/debug/kirin
while [ $# -gt 0 ]; do
    case $1 in
    --size) size=$2; shift 2 ;;
    --app) app=$2; shift 2 ;;
    --) shift; break ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
    esac
done
fakeland=${FAKELAND:-$root/target/tools/fakeland/target/release/fakeland}
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)
socket=$dir/ctl.sock
if [ -S "$socket" ] && "$fakeland" ctl --socket "$socket" info >/dev/null 2>&1; then
    echo "a session is already running on $socket" >&2
    exit 1
fi
rm -f "$socket"
for d in config cache data state; do mkdir -p "$dir/$d"; done
nohup "$fakeland" serve --socket "$socket" --output "$size@60" \
    --window-policy kiosk --exit-with-app --wait-window 30s \
    --env "XDG_CONFIG_HOME=$dir/config" --env "XDG_CACHE_HOME=$dir/cache" \
    --env "XDG_DATA_HOME=$dir/data" --env "XDG_STATE_HOME=$dir/state" \
    -- "$app" "$@" >"$dir/serve.log" 2>&1 &
i=0
until [ -S "$socket" ]; do
    i=$((i + 1))
    [ $i -gt 100 ] && { echo "fakeland did not start; see $dir/serve.log" >&2; exit 1; }
    sleep 0.2
done
"$fakeland" ctl --socket "$socket" wait window >/dev/null
"$fakeland" ctl --socket "$socket" wait settled >/dev/null
echo "$socket"
