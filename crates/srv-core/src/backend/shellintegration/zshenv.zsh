# AgentMux shell integration for zsh: the .zshenv zsh reads first, since ZDOTDIR points at AgentMux's folder.
# Deployed to: <AgentMux's shell folder>/zsh/.zshenv, beside AgentMux's .zshrc.
# It reads the person's own .zshenv from their own folder, then points zsh back at AgentMux's folder, so that zsh
# reads AgentMux's .zshrc next. That reads the person's .zprofile and .zshrc and gives ZDOTDIR back to them.

_agentmux_zsh_dir="$ZDOTDIR"
if [[ -n "${AGENTMUX_USER_ZDOTDIR:-}" ]]; then
    ZDOTDIR="$AGENTMUX_USER_ZDOTDIR"
else
    unset ZDOTDIR
fi
if [[ -f "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
    source "${ZDOTDIR:-$HOME}/.zshenv"
fi
# Their .zshenv may name their own folder (ZDOTDIR=~/.config/zsh): AgentMux's .zshrc reads their files from there.
if [[ -n "${ZDOTDIR:-}" ]]; then
    export AGENTMUX_USER_ZDOTDIR="$ZDOTDIR"
else
    unset AGENTMUX_USER_ZDOTDIR
fi
export ZDOTDIR="$_agentmux_zsh_dir"
unset _agentmux_zsh_dir
