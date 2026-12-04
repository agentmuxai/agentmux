#!/usr/bin/env bash
# The launch script at the top of the portable Linux tarball (AgentMux/agentmux.sh), copied there by build-tarball-linux.sh.
# The one-command installer links it as ~/.local/bin/agentmux, so it finds its own folder by following that link to the real
# file; the folder of the link would have no usr/bin in it. Only `readlink` without options is used: `readlink -f` is not on
# every system the tarball runs on.
SRC="${BASH_SOURCE[0]}"
while [ -L "$SRC" ]; do
    LINK_DIR="$(cd -P "$(dirname "$SRC")" && pwd)"
    SRC="$(readlink "$SRC")"
    case "$SRC" in /*) ;; *) SRC="$LINK_DIR/$SRC" ;; esac
done
DIR="$(cd -P "$(dirname "$SRC")" && pwd)"
export LD_LIBRARY_PATH="$DIR/usr/bin${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# A start-at-login entry must run this script, not the raw launcher.
export AGENTMUX_STABLE_EXE="$DIR/agentmux.sh"
exec "$DIR/usr/bin/agentmux-launcher" "$@"
