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
# The app-menu entry and icons (so the desktop's launcher lists AgentMux, and its dock shows the logo). Written when this
# version has none yet: a fresh install, a new version, a folder that was unpacked by hand. The command people type is
# ~/.local/bin/agentmux when it is a link to this script (it keeps working across updates); else this file. The
# agentmux:// links are registered too, and the older versions' entries of the same file are removed. Best effort: it never
# stops the app from starting, and a tarball without the helper (an older one) skips it.
register_desktop_entry() {
    [ -x "$DIR/install-linux-desktop.sh" ] || return 0
    [ -n "${HOME:-}" ] || return 0
    local exec_path="$DIR/agentmux.sh" link="$HOME/.local/bin/agentmux" target channel version app_id
    if [ -L "$link" ]; then
        target="$(readlink "$link")"
        case "$target" in /*) ;; *) target="$(dirname "$link")/$target" ;; esac
        [ "$target" = "$DIR/agentmux.sh" ] && exec_path="$link"
    fi
    version="$(cat "$DIR/usr/share/agentmux/VERSION" 2>/dev/null)" || return 0
    # The channel the window will advertise: AGENTMUX_CHANNEL, else the one an upgrade recorded in this folder
    # (agentmux-channel, first line; a value with anything outside letters, digits, . _ - is ignored, it names a file
    # below), else the one this build was made for.
    channel="${AGENTMUX_CHANNEL:-}"
    if [ -z "$channel" ]; then
        channel="$(head -n 1 "$DIR/agentmux-channel" 2>/dev/null | tr -d '[:space:]')" || channel=""
        case "$channel" in *[!A-Za-z0-9._-]*) channel="" ;; esac
    fi
    [ -n "$channel" ] || channel="$(cat "$DIR/usr/share/agentmux/CHANNEL" 2>/dev/null || echo stable)"
    app_id="agentmux-${channel}-${version}"
    # Already written for this file: nothing to do (one grep, no copies).
    grep -qxF "Exec=\"$exec_path\" %F" "$HOME/.local/share/applications/$app_id.desktop" 2> /dev/null && return 0
    AGENTMUX_REGISTER_LINKS=1 AGENTMUX_PRUNE_OLD_ENTRIES=1 bash "$DIR/install-linux-desktop.sh" "$exec_path" "$app_id" > /dev/null 2>&1 || true
}
case "${1:-}" in --version|-V) ;; *) register_desktop_entry ;; esac
export LD_LIBRARY_PATH="$DIR/usr/bin${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# A start-at-login entry must run this script, not the raw launcher.
export AGENTMUX_STABLE_EXE="$DIR/agentmux.sh"
exec "$DIR/usr/bin/agentmux-launcher" "$@"
