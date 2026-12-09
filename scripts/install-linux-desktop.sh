#!/usr/bin/env bash
# Install a per-(channel,version) agentmux-<app-id>.desktop + hicolor icon
# files for the current user so that Wayland/X11 window managers (GNOME
# Shell, KWin, sway) can match the running AgentMux window to a desktop
# entry and display the AgentMux logo in the taskbar/dock/launcher.
#
# Idempotent: re-runs are safe and update the .desktop's Exec= line if it
# changed (e.g. switching between dev binary, portable bundle, and AppImage).
#
# The matching contract:
#   - agentmux-cef sets xdg_toplevel.app_id = "agentmux-<channel>-<version>"
#     via the WindowDelegate::linux_window_properties override
#     (crates/cef/src/app/window_settings.rs::linux_app_id()).
#   - This script installs ~/.local/share/applications/<app-id>.desktop —
#     basename and StartupWMClass both match that app_id.
#   - The .desktop's Icon=agentmux references the shared icon installed
#     under ~/.local/share/icons/hicolor/<size>x<size>/apps/agentmux.png
#     (icons are identical across channels/versions, so they aren't
#     duplicated per app_id).
#
# One file per app_id means two different instances (different channel
# and/or version) each get their own desktop entry and thus their own dock
# icon, instead of one instance's install overwriting the other's — that
# overwrite was the root cause of two isolated AgentMux instances sharing
# a single dock entry.
#
# Usage:
#   bash scripts/install-linux-desktop.sh <exec-path> [app-id]
#       <exec-path>  absolute path to the binary or AppImage that the
#                    .desktop's Exec= should point to.
#       [app-id]     the wayland_app_id/WM_CLASS this instance's window(s)
#                    advertise (see linux_app_id() above). Defaults to the
#                    legacy static "agentmux" for callers that don't know
#                    their channel/version at install time.
#
#   bash scripts/install-linux-desktop.sh --uninstall <exec-path> [<exec-path>...]
#       The opposite: removes what an install of those exec paths put in the
#       user's folders, and nothing else (see the block below). Set
#       AGENTMUX_DRY_RUN=1 to only list what it would remove.

set -euo pipefail

# Per the Desktop Entry Specification (§Exec): paths containing spaces or
# any reserved character — space, tab, newline, " ` $ \ < > ~ | & ; * ? # ( ) —
# must be enclosed in double quotes, with each ", `, $, \ inside the path
# backslash-escaped. AppImages frequently end up under paths with spaces
# (e.g. "~/My Apps/AgentMux.AppImage"); without quoting, launcher clicks
# silently fail because the parser splits the path into multiple arg tokens.
#
# Always quote (cheap and never wrong) and escape the four special chars.
# Use bash string substitution rather than sed for the template replacement
# so reserved path chars don't get re-interpreted as sed metacharacters.
escape_for_desktop_exec() {
    local s="$1"
    s="${s//\\/\\\\}"   # \ → \\
    s="${s//\"/\\\"}"   # " → \"
    s="${s//\$/\\\$}"   # $ → \$
    s="${s//\`/\\\`}"   # ` → \`
    printf '"%s"' "$s"
}

# --uninstall <exec-path>...: removes what an install of those exec paths put in the user's folders (the portable's
# `agentmux.sh --uninstall` calls it with its own file and with ~/.local/bin/agentmux when that links to it):
#   - the app-menu entries (agentmux.desktop, agentmux-*.desktop, agentmux-links.desktop) whose Exec= starts one of those
#     files. An entry that starts another file (a dev build, another install, an AppImage) stays;
#   - the agentmux:// default handler in mimeapps.list, when it names agentmux-links.desktop and that entry is gone (a
#     handler pointing at a missing entry makes the desktop offer to open links with nothing);
#   - the icons, when no other agentmux*.desktop entry is left (they are one set for every install, so another install or
#     a dev build still needs them).
# It never touches ~/.agentmux or the keyring: they are the person's data, not the install's. AGENTMUX_DRY_RUN=1 lists
# what it would remove and changes nothing.
if [ "${1:-}" = "--uninstall" ]; then
    shift
    [ "$#" -gt 0 ] || { echo "usage: $0 --uninstall <absolute-exec-path>..." >&2; exit 1; }
    for e in "$@"; do
        case "$e" in /*) ;; *) echo "ERROR: <exec-path> must be absolute, got: $e" >&2; exit 1 ;; esac
    done
    U_APPS="$HOME/.local/share/applications"
    U_ICONS="$HOME/.local/share/icons/hicolor"
    U_DRY="${AGENTMUX_DRY_RUN:-}"
    u_removed=0
    u_links_gone=0
    u_left=0
    for f in "$U_APPS"/agentmux.desktop "$U_APPS"/agentmux-*.desktop; do
        [ -f "$f" ] || continue
        line="$(grep -m1 '^Exec=' "$f" 2> /dev/null || true)"
        mine=0
        for e in "$@"; do
            q="$(escape_for_desktop_exec "$e")"
            case "$line" in "Exec=$q "*) mine=1 ;; esac
        done
        if [ "$mine" = 1 ]; then
            if [ "$U_DRY" = 1 ]; then echo "would remove $f"; else rm -f "$f" && echo "removed $f"; fi
            u_removed=$((u_removed + 1))
            [ "$(basename "$f")" = agentmux-links.desktop ] && u_links_gone=1
        else
            u_left=$((u_left + 1))
        fi
    done
    # The start-at-login entry the app writes (one file, whichever install turned it on): removed when it starts one of
    # these files, so it does not run a program that is gone at every login. The launcher's own
    # --remove-autostart-for-this-install is not used: it matches files under usr/bin, and the entry runs agentmux.sh.
    as="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/agentmux.desktop"
    if [ -f "$as" ]; then
        line="$(grep -m1 '^Exec=' "$as" 2> /dev/null || true)"
        for e in "$@"; do
            q="$(escape_for_desktop_exec "$e")"
            case "$line" in
                "Exec=$q "*)
                    if [ "$U_DRY" = 1 ]; then echo "would remove $as"; else rm -f "$as" && echo "removed $as"; fi
                    break ;;
            esac
        done
    fi
    [ -e "$U_APPS/agentmux-links.desktop" ] || u_links_gone=1
    if [ "$u_links_gone" = 1 ]; then
        for ml in "${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list" "$U_APPS/mimeapps.list"; do
            [ -f "$ml" ] || continue
            grep -qE '^x-scheme-handler/agentmux=(.*;)?agentmux-links\.desktop(;|$)' "$ml" 2> /dev/null || continue
            if [ "$U_DRY" = 1 ]; then echo "would drop agentmux-links.desktop from the agentmux:// handler in $ml"; continue; fi
            tmp="$(mktemp)"
            awk -v key='x-scheme-handler/agentmux' -v desk='agentmux-links.desktop' '
                index($0, key "=") == 1 {
                    n = split(substr($0, length(key) + 2), a, ";"); out = ""
                    for (i = 1; i <= n; i++) if (a[i] != "" && a[i] != desk) out = out a[i] ";"
                    if (out != "") print key "=" out
                    next
                }
                { print }' "$ml" > "$tmp" && cat "$tmp" > "$ml"
            rm -f "$tmp"
            echo "dropped agentmux-links.desktop from the agentmux:// handler in $ml"
        done
    fi
    if [ "$u_left" = 0 ]; then
        for size in 16 32 48 64 128 256 512; do
            i="$U_ICONS/${size}x${size}/apps/agentmux.png"
            [ -f "$i" ] || continue
            if [ "$U_DRY" = 1 ]; then echo "would remove $i"; else rm -f "$i" && echo "removed $i"; fi
        done
        i="$U_ICONS/scalable/apps/agentmux.svg"
        if [ -f "$i" ]; then
            if [ "$U_DRY" = 1 ]; then echo "would remove $i"; else rm -f "$i" && echo "removed $i"; fi
        fi
    elif [ "$u_removed" -gt 0 ] || [ -f "$U_ICONS/256x256/apps/agentmux.png" ]; then
        echo "kept the icons: $u_left other AgentMux entr$([ "$u_left" = 1 ] && echo y || echo ies) in $U_APPS still use them"
    fi
    if [ "$U_DRY" != 1 ]; then
        update-desktop-database "$U_APPS" 2> /dev/null || true
        gtk-update-icon-cache -f "$U_ICONS" 2> /dev/null || true
    fi
    exit 0
fi

EXEC_PATH="${1:?usage: $0 <absolute-exec-path> [app-id]}"
case "$EXEC_PATH" in
    /*) ;;
    *) echo "ERROR: <exec-path> must be absolute, got: $EXEC_PATH" >&2; exit 1 ;;
esac
APP_ID="${2:-agentmux}"
case "$APP_ID" in
    */*) echo "ERROR: <app-id> must not contain '/', got: $APP_ID" >&2; exit 1 ;;
esac

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APPS_DIR="$HOME/.local/share/applications"
ICONS_ROOT="$HOME/.local/share/icons/hicolor"

# Resolve where the assets/ tree lives. Two valid layouts:
#   1. dev / source tree   — script at <repo>/scripts/, assets at <repo>/assets/linux/
#   2. inside an AppImage  — script + assets/ both at the AppImage root
# Try the AppImage layout first (script_dir/assets/linux), then the dev layout
# (script_dir/../assets/linux). Bail with a clear error if neither resolves.
ASSETS_BASE=""
for candidate in "$SCRIPT_DIR/assets/linux" "$SCRIPT_DIR/../assets/linux"; do
    if [ -f "$candidate/agentmux.desktop" ]; then
        ASSETS_BASE="$(cd "$candidate" && pwd)"
        break
    fi
done
if [ -z "$ASSETS_BASE" ]; then
    echo "ERROR: assets/linux/agentmux.desktop not found near $SCRIPT_DIR" >&2
    echo "       checked: $SCRIPT_DIR/assets/linux, $SCRIPT_DIR/../assets/linux" >&2
    exit 1
fi
TEMPLATE="$ASSETS_BASE/agentmux.desktop"
ICON_SRC_ROOT="$ASSETS_BASE/icons/hicolor"

mkdir -p "$APPS_DIR"

# 1. Install raster icons
for size in 16 32 48 64 128 256 512; do
    src="$ICON_SRC_ROOT/${size}x${size}/apps/agentmux.png"
    dst="$ICONS_ROOT/${size}x${size}/apps/agentmux.png"
    if [ -f "$src" ]; then
        mkdir -p "$(dirname "$dst")"
        cp -f "$src" "$dst"
    fi
done

# 2. Install scalable SVG (for HiDPI / vector-aware launchers)
svg_src="$ICON_SRC_ROOT/scalable/apps/agentmux.svg"
if [ -f "$svg_src" ]; then
    mkdir -p "$ICONS_ROOT/scalable/apps"
    cp -f "$svg_src" "$ICONS_ROOT/scalable/apps/agentmux.svg"
fi

# 3. Render .desktop with Exec= substituted (quoted by escape_for_desktop_exec, above).
quoted_exec="$(escape_for_desktop_exec "$EXEC_PATH")"

desktop="$APPS_DIR/${APP_ID}.desktop"
template_content="$(<"$TEMPLATE")"
template_content="${template_content//__EXEC__/$quoted_exec}"
template_content="${template_content//__WMCLASS__/$APP_ID}"
printf '%s\n' "$template_content" > "$desktop"
chmod 644 "$desktop"

# 3b. agentmux:// links (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R18): a hidden entry that declares the
#     scheme, one name for every install, so the AgentMux run last takes the links. The link goes after "--": the
#     launcher reads nothing after it but the link (crates/launcher/src/launch_link.rs). It is made the default
#     handler unless the person chose another program for agentmux:// links. Only an install registers it
#     (AGENTMUX_REGISTER_LINKS=1, which the AppImage's AppRun passes): `task dev` runs this script too, and a dev
#     build must not take the links of the AgentMux the person uses.
links_template="$ASSETS_BASE/agentmux-links.desktop"
if [ "${AGENTMUX_REGISTER_LINKS:-}" = 1 ] && [ -f "$links_template" ]; then
    links="$APPS_DIR/agentmux-links.desktop"
    links_content="$(<"$links_template")"
    links_content="${links_content//__EXEC__/$quoted_exec}"
    printf '%s\n' "$links_content" > "$links"
    chmod 644 "$links"
    chosen="$(xdg-mime query default x-scheme-handler/agentmux 2>/dev/null || true)"
    if [ -z "$chosen" ] || [ "$chosen" = "agentmux-links.desktop" ]; then
        xdg-mime default agentmux-links.desktop x-scheme-handler/agentmux 2>/dev/null || true
    fi
fi

# 3c. A portable install is updated in place or into a new folder, and each version is its own app id, so an older
#     version's entry would stay in the launcher beside this one. AGENTMUX_PRUNE_OLD_ENTRIES=1 (the portable's
#     agentmux.sh and install.sh set it) removes the other agentmux-*.desktop entries that start the very same file:
#     they are this install's own older versions. An entry that starts another file (a dev build, an AppImage) stays.
#     An AppImage is a new file for every version (AgentMux_<version>_amd64.AppImage), so the same-file rule never
#     matches there and the launcher listed AgentMux once per version it had run. For an AppImage, an entry of the SAME
#     channel is also an older version of this install when it starts another AppImage in the SAME folder, or starts a
#     file that no longer exists. Another channel's entry, an entry that starts a program elsewhere (a dev build, another
#     install) and one that starts a file that still exists outside this folder stay: each app id has its own entry on
#     purpose, so two instances side by side keep their own dock icon.
if [ "${AGENTMUX_PRUNE_OLD_ENTRIES:-}" = 1 ]; then
    # `agentmux-<channel>-<x.y.z...>` -> `<channel>`; empty for an id that does not have that shape (the legacy "agentmux").
    channel_of() { printf '%s' "$1" | sed -nE 's/^agentmux-(.+)-[0-9]+\.[0-9]+\.[0-9]+.*$/\1/p'; }
    case "$EXEC_PATH" in *.AppImage | *.appimage) is_appimage=1 ;; *) is_appimage=0 ;; esac
    my_channel="$(channel_of "$APP_ID")"
    exec_dir_prefix="$(escape_for_desktop_exec "${EXEC_PATH%/*}/")"
    exec_dir_prefix="Exec=${exec_dir_prefix%\"}"
    for old in "$APPS_DIR"/agentmux-*.desktop; do
        [ -f "$old" ] || continue
        [ "$old" = "$desktop" ] && continue
        [ "$old" = "$APPS_DIR/agentmux-links.desktop" ] && continue
        if grep -qxF "Exec=$quoted_exec %F" "$old" 2>/dev/null; then rm -f "$old"; continue; fi
        [ "$is_appimage" = 1 ] && [ -n "$my_channel" ] || continue
        [ "$(channel_of "$(basename "$old" .desktop)")" = "$my_channel" ] || continue
        line="$(grep -m1 '^Exec=' "$old" 2>/dev/null || true)"
        # Another AppImage in this folder: the text after the folder is a bare file name ending in .AppImage.
        rest="${line#"$exec_dir_prefix"}"
        if [ "$rest" != "$line" ]; then
            case "$rest" in */*) ;; *.AppImage\"\ * | *.appimage\"\ *) rm -f "$old"; continue ;; esac
        fi
        # A file that is gone: the path in the quoted Exec=, with the escapes undone.
        target="${line#Exec=\"}"
        [ "$target" != "$line" ] || continue
        target="$(printf '%s' "${target%\" *}" | sed -e 's/\\\(["$`\\]\)/\1/g')"
        case "$target" in /*) [ -e "$target" ] || rm -f "$old" ;; esac
    done
fi

# 4. Refresh caches (best-effort; tools may be absent on minimal systems)
update-desktop-database "$APPS_DIR" 2>/dev/null || true
gtk-update-icon-cache -f "$ICONS_ROOT" 2>/dev/null || true

echo "✓ Installed $desktop with Exec=$EXEC_PATH"
