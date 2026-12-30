// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ForkProviderFallbackBanner — what a fork's pane says it did not get from its parent:
 *
 * - its provider has no equivalent to Claude's `--fork-session`, so it started a fresh conversation
 *   (SPEC_AGENT_QUICK_FORK_NEW_TAB_2026_08_21.md §4.4);
 * - the parent's history was not copied into the pane, and why.
 *
 * Both are block meta (`noteForkPane` in `quick-fork.ts`), not messages in the conversation: there is no seam to push
 * one in before the pane's stream mounts. Like `AgentDisconnectedBanner` a note has no close button, so it can't be
 * swiped away by accident the way a toast could. It stays with the pane; the history note shows only while the pane
 * holds the fork it names.
 */

import { Show, type Accessor, type JSX } from "solid-js";
import { FORK_HISTORY_NOT_COPIED_META_KEY, FORK_NO_HISTORY_FALLBACK_META_KEY } from "@/app/view/agent/quick-fork";
import { t } from "@/app/i18n/i18n";

interface ForkProviderFallbackBannerProps {
    /** The pane's own block meta, e.g. `block()?.meta`. */
    meta: Accessor<MetaType | undefined>;
}

export const ForkProviderFallbackBanner = (
    props: ForkProviderFallbackBannerProps,
): JSX.Element => {
    // Why a fork's pane lacks its parent's history, while the pane still shows that fork.
    const notCopied = () => {
        const note = props.meta()?.[FORK_HISTORY_NOT_COPIED_META_KEY];
        return note && note.agentId === props.meta()?.["agentId"] ? note.reason : undefined;
    };
    return (
        <>
            <Show when={props.meta()?.[FORK_NO_HISTORY_FALLBACK_META_KEY]}>
                <Note message={t("forkFallback.message")} />
            </Show>
            <Show when={notCopied()}>{(reason) => <Note message={t("forkHistory.notCopied", { reason: reason() })} />}</Show>
        </>
    );
};

const Note = (props: { message: string }): JSX.Element => (
    <div class="fork-provider-fallback-banner" role="status" aria-live="polite">
        <span class="fork-provider-fallback-banner-icon" aria-hidden="true">
            {"⚠"}
        </span>
        <span class="fork-provider-fallback-banner-message">{props.message}</span>
    </div>
);

ForkProviderFallbackBanner.displayName = "ForkProviderFallbackBanner";
