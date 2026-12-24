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
# Whether ~/.local/bin/agentmux (the command the one-command installer makes) is a link to this folder's agentmux.sh, or,
# given folders, to the one of any of them.
link_is_ours() {
    local link="$HOME/.local/bin/agentmux" target f
    [ -L "$link" ] || return 1
    target="$(readlink "$link")"
    case "$target" in /*) ;; *) target="$(dirname "$link")/$target" ;; esac
    for f in "${@:-$DIR}"; do [ "$target" = "$f/agentmux.sh" ] && return 0; done
    return 1
}
# An in-app upgrade unpacks the new version beside the folder it came from, which would leave ~/.local/bin/agentmux (and the
# app-menu entry that goes through it) starting the old one. A link to the agentmux.sh of an older AgentMux folder next to
# this one is moved here; any other link is left alone.
follow_upgrade() {
    [ -n "${HOME:-}" ] || return 0
    local link="$HOME/.local/bin/agentmux" target old mine theirs
    [ -L "$link" ] || return 0
    target="$(readlink "$link")"
    case "$target" in /*) ;; *) target="$(dirname "$link")/$target" ;; esac
    [ "${target##*/}" = agentmux.sh ] || return 0
    old="$(cd -P "$(dirname "$target")" 2> /dev/null && pwd)" || return 0
    [ "$old" != "$DIR" ] && [ "$(dirname "$old")" = "$(dirname "$DIR")" ] || return 0
    case "${old##*/}" in AgentMux|AgentMux-*) ;; *) return 0 ;; esac
    mine="$(cat "$DIR/usr/share/agentmux/VERSION" 2> /dev/null)" || return 0
    theirs="$(cat "$old/usr/share/agentmux/VERSION" 2> /dev/null)" || return 0
    [ "$mine" != "$theirs" ] && [ "$(printf '%s\n%s\n' "$theirs" "$mine" | sort -V | tail -n 1)" = "$mine" ] || return 0
    ln -sfn "$DIR/agentmux.sh" "$link" 2> /dev/null || true
}
# The app-menu entry and icons (so the desktop's launcher lists AgentMux, and its dock shows the logo). Written when this
# version has none yet: a fresh install, a new version, a folder that was unpacked by hand. The command people type is
# ~/.local/bin/agentmux when it is a link to this script (it keeps working across updates); else this file. The
# agentmux:// links are registered too, and the older versions' entries of the same file are removed. Best effort: it never
# stops the app from starting, and a tarball without the helper (an older one) skips it.
register_desktop_entry() {
    [ -x "$DIR/install-linux-desktop.sh" ] || return 0
    [ -n "${HOME:-}" ] || return 0
    local exec_path="$DIR/agentmux.sh" link="$HOME/.local/bin/agentmux" channel version app_id
    link_is_ours && exec_path="$link"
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
# agentmux.sh --uninstall [--purge] [--yes] [--dry-run]: takes out what installing put in the user's folders, and says what it
# kept. Removed: the app-menu entries and icons (install-linux-desktop.sh --uninstall; an entry that starts another file stays),
# the agentmux:// link handler when it is this install's, ~/.local/bin/agentmux when it links to a folder being removed, and this folder
# itself when it is where the installer unpacks it (~/.local/share/agentmux/AgentMux; a folder unpacked by hand is left, with
# the command to delete it). Kept: ~/.agentmux (agents, workspaces, settings) and the entries AgentMux keeps in the system
# keyring; --purge deletes those too, after asking (or with --yes). The PATH lines that install.sh added to a shell startup
# file stay: they only put ~/.local/bin on the PATH.
# The AgentMux programs running as this user, wherever they were started from: "pid path", one per line. The proc folder is
# a parameter so the self-test can use a made-up one.
agentmux_processes() {
    local exe path pid base proc="${AGENTMUX_UNINSTALL_PROC:-/proc}"
    for exe in "$proc"/[0-9]*/exe; do
        path="$(readlink "$exe" 2> /dev/null)" || continue
        path="${path% (deleted)}"
        base="${path##*/}"
        case "$base" in agentmux|agentmux-launcher|agentmux-cef|agentmux-srv|agentmux-srv-*) ;; *) continue ;; esac
        pid="${exe#"$proc"/}"; pid="${pid%/exe}"
        echo "$pid $path"
    done
}
uninstall_agentmux() {
    local purge=0 yes=0 dry=0 a f execs folders installed standard=0 data="$HOME/.agentmux" link="$HOME/.local/bin/agentmux" ans=""
    [ -n "${HOME:-}" ] || { echo "agentmux --uninstall: HOME is not set" >&2; return 1; }
    # What the installer and in-app upgrades made: AgentMux and AgentMux-<version> in the installer's own location.
    folders=("$DIR")
    installed="$(cd -P "$HOME/.local/share/agentmux" 2> /dev/null && pwd)" || installed=""
    case "${DIR##*/}" in AgentMux|AgentMux-*) [ "$(dirname "$DIR")" = "$installed" ] && standard=1 ;; esac
    if [ "$standard" = 1 ]; then
        for f in "$installed"/AgentMux "$installed"/AgentMux-*; do
            [ "$f" != "$DIR" ] && [ ! -L "$f" ] && [ -f "$f/agentmux.sh" ] && folders+=("$f")
        done
    fi
    for a in "$@"; do
        case "$a" in
            --purge) purge=1 ;;
            --yes|-y) yes=1 ;;
            --dry-run) dry=1 ;;
            -h|--help)
                echo "Usage: agentmux --uninstall [--purge] [--yes] [--dry-run]"
                echo "  Removes the app-menu entries, icons, link handler and ~/.local/bin/agentmux that installing AgentMux made."
                echo "  Keeps your data in ~/.agentmux and the keyring entries. --purge deletes those too (asks first; --yes skips the question)."
                echo "  --dry-run lists what would be removed and changes nothing."
                return 0 ;;
            *) echo "agentmux --uninstall: unknown option $a (see --uninstall --help)" >&2; return 2 ;;
        esac
    done
    if [ "$purge" = 1 ] && [ "$yes" = 0 ] && [ "$dry" = 0 ]; then
        if [ -t 0 ]; then
            printf 'This deletes %s (your agents, workspaces and settings) and the AgentMux entries in the system keyring. Type yes to go on: ' "$data" >&2
            read -r ans || ans=""
            [ "$ans" = yes ] || { echo "Nothing was removed." >&2; return 1; }
        else
            echo "agentmux --uninstall --purge deletes your data: run it in a terminal to be asked, or add --yes." >&2
            return 1
        fi
    fi
    # Not while it runs: the folder holds the running program, and a window left open would lose its files.
    if [ "$dry" = 0 ]; then
        local exe path
        for exe in /proc/[0-9]*/exe; do
            path="$(readlink "$exe" 2> /dev/null)" || continue
            for f in "${folders[@]}"; do
                case "$path" in "$f"/usr/bin/*) echo "AgentMux is running from $f: quit it (every window), then run --uninstall again. Nothing was removed." >&2; return 1 ;; esac
            done
        done
        # --purge deletes ~/.agentmux, which every install, channel and dev build of this user shares: not while any of them runs.
        if [ "$purge" = 1 ]; then
            local others
            others="$(agentmux_processes)"
            if [ -n "$others" ]; then
                echo "AgentMux is running (below), and --purge would delete the data it is using in $data. Quit every AgentMux (all windows, installed or dev builds), then run --uninstall --purge again. Nothing was removed." >&2
                printf '%s\n' "$others" | head -n 5 | sed 's/^/  /' >&2
                return 1
            fi
        fi
    fi
    execs=()
    for f in "${folders[@]}"; do execs+=("$f/agentmux.sh"); done
    link_is_ours "${folders[@]}" && execs+=("$link")
    echo "Uninstalling AgentMux ($DIR)$([ "$dry" = 1 ] && echo ' (dry run: nothing is changed)')"
    if [ -x "$DIR/install-linux-desktop.sh" ]; then
        AGENTMUX_DRY_RUN="$([ "$dry" = 1 ] && echo 1)" bash "$DIR/install-linux-desktop.sh" --uninstall "${execs[@]}" || echo "could not remove the app-menu entries" >&2
    else
        echo "this folder has no install-linux-desktop.sh (an older build): the app-menu entries in ~/.local/share/applications were not touched" >&2
    fi
    if link_is_ours "${folders[@]}"; then
        if [ "$dry" = 1 ]; then echo "would remove $link"; else rm -f "$link" && echo "removed $link"; fi
    fi
    if [ "$purge" = 1 ]; then
        if [ -d "$data" ]; then
            if [ "$dry" = 1 ]; then echo "would remove $data"; else rm -rf "$data" && echo "removed $data"; fi
        fi
        if command -v secret-tool > /dev/null 2>&1; then
            if [ "$dry" = 1 ]; then echo "would clear the AgentMux entries in the system keyring (secret-tool clear service agentmux)"
            elif secret-tool clear service agentmux > /dev/null 2>&1; then echo "cleared the AgentMux entries in the system keyring"
            else echo "could not clear the keyring entries: remove the ones named agentmux in your keyring app (Passwords and Keys, KWalletManager)" >&2; fi
        else
            echo "secret-tool is not installed, so the keyring entries were not touched: remove the ones named agentmux in your keyring app"
        fi
    else
        echo "Kept: your data in $data (agents, workspaces, settings) and AgentMux's entries in the system keyring. Run with --purge to delete those too."
    fi
    if [ "$standard" = 1 ]; then
        for f in "${folders[@]}"; do
            if [ "$dry" = 1 ]; then echo "would remove $f"
            elif rm -rf "$f"; then echo "removed $f"
            else echo "could not remove $f: delete it yourself (rm -rf '$f')" >&2; fi
        done
        [ "$dry" = 1 ] || rmdir "$installed" 2> /dev/null
    else
        echo "Kept: the program folder $DIR (it was not put there by the installer). Delete it with:  rm -rf '$DIR'"
    fi
    echo "The PATH lines install.sh added to your shell's startup file (between \"# >>> agentmux PATH >>>\" and \"# <<< agentmux PATH <<<\") are left: delete them if you do not want ~/.local/bin on your PATH."
}
case "${1:-}" in --uninstall) shift; uninstall_agentmux "$@"; exit $? ;; esac
# The launcher runs this once the version it started is up: a version that never starts does not take the command.
case "${1:-}" in --follow-upgrade) follow_upgrade; register_desktop_entry; exit 0 ;; esac
case "${1:-}" in --version|-V) ;; *) register_desktop_entry ;; esac
export LD_LIBRARY_PATH="$DIR/usr/bin${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# A start-at-login entry must run this script, not the raw launcher.
export AGENTMUX_STABLE_EXE="$DIR/agentmux.sh"
exec "$DIR/usr/bin/agentmux-launcher" "$@"
