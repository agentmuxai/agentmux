# AgentMux shell integration for zsh
# Deployed to: ~/.agentmux/shell/zsh/.zshrc
# Loaded via: ZDOTDIR=~/.agentmux/shell/zsh (zsh picks up .zshrc automatically, after .zshenv beside it)

# wsh has been retired — AGENTMUX is now a plain "1" sentinel.
# See docs/specs/archive/SPEC_RETIRE_WSH_2026_04_12.md.

# macOS's /etc/zshrc, read before this file, puts the history in ZDOTDIR: our folder, which is one AgentMux version's.
# The person's history stays in their own file (in their zsh folder, or their home), shared with every other terminal.
# Anything their own files set wins.
_agentmux_si_ours="$ZDOTDIR"
_agentmux_si_theirs="${AGENTMUX_USER_ZDOTDIR:-}"
_agentmux_si_history() {
    if [[ -n "$_agentmux_si_ours" && "$HISTFILE" == "$_agentmux_si_ours"/* ]]; then
        HISTFILE="${_agentmux_si_theirs:-$HOME}/.zsh_history"
    fi
}
_agentmux_si_history

# The person's own zsh folder, which AgentMux's .zshenv recorded (none: their home). ZDOTDIR is theirs again from
# here on, so their files, the installers they run and zsh itself (.zlogin, a later `exec zsh`) see their folder.
if [[ -n "${AGENTMUX_USER_ZDOTDIR:-}" ]]; then
    export ZDOTDIR="$AGENTMUX_USER_ZDOTDIR"
else
    unset ZDOTDIR
fi
unset AGENTMUX_USER_ZDOTDIR

# Source login profile (Homebrew shellenv and other login-shell setup live here)
if [ -f "${ZDOTDIR:-$HOME}/.zprofile" ]; then
    source "${ZDOTDIR:-$HOME}/.zprofile"
fi

# Source the person's own .zshrc (zsh read AgentMux's instead, through ZDOTDIR)
if [ -f "${ZDOTDIR:-$HOME}/.zshrc" ]; then
    source "${ZDOTDIR:-$HOME}/.zshrc"
fi
# A ~/.zshrc written for ZDOTDIR (${ZDOTDIR:-$HOME}/.zsh_history) points into our folder too.
_agentmux_si_history

# ─── Shell Integration ────────────────────────────────────────────────────────

_agentmux_si_blocked() {
    [[ -n "$TMUX" || -n "$STY" || "$TERM" == tmux* || "$TERM" == screen* ]]
}

_agentmux_si_urlencode() {
    if (( $+functions[omz_urlencode] )); then
        omz_urlencode -P "$1" # -P: a space as %20, not +, which stays a + when decoded
    else
        local s="$1"
        s=${s//%/%25}
        s=${s// /%20}
        s=${s//#/%23}
        s=${s//\?/%3F}
        s=${s//&/%26}
        s=${s//;/%3B}
        s=${s//+/%2B}
        printf '%s' "$s"
    fi
}

_agentmux_si_osc7() {
    _agentmux_si_blocked && return
    local encoded_pwd
    encoded_pwd=$(_agentmux_si_urlencode "$PWD")
    printf '\033]7;file://%s%s\007' "$HOST" "$encoded_pwd"
}

_agentmux_si_json_escape() {
    local s="$1"
    s="${s//\\/\\\\}"
    s="${s//\"/\\\"}"
    printf '%s' "$s"
}

typeset -g _AGENTMUX_SI_LAST_AGENT=""

# Send AGENTMUX_AGENT_ID via OSC 16162;E on every prompt (only when changed)
_agentmux_si_agent_env() {
    _agentmux_si_blocked && return
    local current_agent=""
    if [[ -n "$AGENTMUX_AGENT_ID" ]]; then
        current_agent="AGENTMUX_AGENT_ID:$AGENTMUX_AGENT_ID"
    fi
    if [[ "$current_agent" != "$_AGENTMUX_SI_LAST_AGENT" ]]; then
        _AGENTMUX_SI_LAST_AGENT="$current_agent"
        if [[ -n "$AGENTMUX_AGENT_ID" ]]; then
            local escaped
            escaped=$(_agentmux_si_json_escape "$AGENTMUX_AGENT_ID")
            local payload="{\"AGENTMUX_AGENT_ID\":\"$escaped\""
            payload="$payload}"
            printf '\033]16162;E;%s\007' "$payload"
        else
            printf '\033]16162;E;{}\007'
        fi
    fi
}

_agentmux_si_precmd() {
    _agentmux_si_blocked && return
    _agentmux_si_osc7
    _agentmux_si_agent_env
}

# ─── muxlog ───────────────────────────────────────────────────────────────────
# Discover, render & follow AgentMux logs across every running instance.
# Delegates to the shared Node core (muxlog.mjs). `muxlog help` for full usage,
# `muxlog ls` to list every instance's logs.
_AGENTMUX_MUXLOG_JS="${${(%):-%x}:A:h}/../muxlog.mjs"
muxlog() {
    if command -v node >/dev/null 2>&1 && [ -f "$_AGENTMUX_MUXLOG_JS" ]; then
        node "$_AGENTMUX_MUXLOG_JS" "$@"
        return
    fi
    # Fallback (no node / core missing): legacy pointer-based tail.
    local target="${1:-host}" action="${2:-tail}"
    [ -z "$AGENTMUX_LOG_DIR" ] && { echo "AGENTMUX_LOG_DIR not set — run inside an AgentMux terminal" >&2; return 1; }
    local ptr="$AGENTMUX_LOG_DIR/current-${target}-v${AGENTMUX_VERSION}.path"
    [ -f "$ptr" ] || { echo "muxlog: Node core unavailable and no pointer for '$target'" >&2; return 1; }
    local pc logfile; pc="$(cat "$ptr")"
    case "$pc" in /* | ?:[/\\]*) logfile="$pc" ;; *) logfile="$AGENTMUX_LOG_DIR/$pc" ;; esac
    case "$action" in tail) tail -f "$logfile" ;; cat) cat "$logfile" ;; *) grep "$action" "$logfile" ;; esac
}

# ─── muxspect ───────────────────────────────────────────────────────────────
# Live process/turn-state introspection for the CURRENT instance (muxlog's
# live-state sibling). Delegates to the shared Node core (muxspect.mjs).
# `muxspect help` for usage. No non-Node fallback: introspection needs a real
# authenticated HTTP call.
_AGENTMUX_MUXSPECT_JS="${${(%):-%x}:A:h}/../muxspect.mjs"
muxspect() {
    if command -v node >/dev/null 2>&1 && [ -f "$_AGENTMUX_MUXSPECT_JS" ]; then
        node "$_AGENTMUX_MUXSPECT_JS" "$@"
        return
    fi
    echo "muxspect: Node unavailable or core missing at $_AGENTMUX_MUXSPECT_JS" >&2
    return 1
}

# ─── muxopen ────────────────────────────────────────────────────────────────
# Launch an agent into a pane from the terminal (no GUI). Constructive
# sibling of the stop verbs. `muxopen help` for usage.
_AGENTMUX_MUXOPEN_JS="${${(%):-%x}:A:h}/../muxopen.mjs"
muxopen() {
    if command -v node >/dev/null 2>&1 && [ -f "$_AGENTMUX_MUXOPEN_JS" ]; then
        node "$_AGENTMUX_MUXOPEN_JS" "$@"
        return
    fi
    echo "muxopen: Node unavailable or core missing at $_AGENTMUX_MUXOPEN_JS" >&2
    return 1
}

# ─── muxsh ──────────────────────────────────────────────────────────────────
# Open editor/browser panes from the terminal (no GUI). `muxsh help` for
# usage.
_AGENTMUX_MUXSH_JS="${${(%):-%x}:A:h}/../muxsh.mjs"
muxsh() {
    if command -v node >/dev/null 2>&1 && [ -f "$_AGENTMUX_MUXSH_JS" ]; then
        node "$_AGENTMUX_MUXSH_JS" "$@"
        return
    fi
    echo "muxsh: Node unavailable or core missing at $_AGENTMUX_MUXSH_JS" >&2
    return 1
}

autoload -U add-zsh-hook
add-zsh-hook precmd _agentmux_si_precmd
add-zsh-hook chpwd  _agentmux_si_osc7
