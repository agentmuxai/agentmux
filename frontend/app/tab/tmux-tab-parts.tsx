// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What marks a tab mirrored from a tmux session: a small "tmux" chip in its tab, and, while the link to tmux is
 * down, a line over its panes saying AgentMux is reconnecting (the panes keep what they last showed). Both read
 * the tab's meta (`tmux:session`, `tmux:link`), which the mirror writes.
 */

import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { Show, type JSX } from "solid-js";

type TabMeta = Record<string, unknown> | undefined;

/** The tmux session a tab mirrors, or "" for an ordinary tab. */
export function tmuxSessionOf(meta: TabMeta): string {
    const session = meta?.["tmux:session"];
    return typeof session === "string" ? session : "";
}

/** Whether the link to the session's tmux is down. */
export function tmuxLinkDown(meta: TabMeta): boolean {
    return meta?.["tmux:link"] === "down";
}

export function TmuxChip(props: { meta: TabMeta }): JSX.Element {
    return (
        <Show when={tmuxSessionOf(props.meta)}>
            {(session) => (
                <span
                    class="tab-tmux"
                    classList={{ "tab-tmux-down": tmuxLinkDown(props.meta) }}
                    {...tip(t(tmuxLinkDown(props.meta) ? "tmux.chip.down" : "tmux.chip.title", { session: session() }))}
                >
                    {t("tmux.chip")}
                </span>
            )}
        </Show>
    );
}

export function TmuxLinkBanner(props: { meta: TabMeta }): JSX.Element {
    return (
        <Show when={tmuxSessionOf(props.meta) && tmuxLinkDown(props.meta)}>
            <div class="tmux-link-banner" role="status">
                {t("tmux.link.down", { session: tmuxSessionOf(props.meta) })}
            </div>
        </Show>
    );
}
