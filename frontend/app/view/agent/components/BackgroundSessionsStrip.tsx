// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * BackgroundSessionsStrip — tells the person which browser pages the agent has open in the background, with no window
 * on any screen (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4.1). One row per session, with the page it
 * is on now and a Show button that brings its window into view.
 *
 * srv keeps the list of pane ids in this pane's meta (`agent:bgsessions`); each row reads the session's own address and
 * title, so a page the agent navigates to is shown as it is, not as it was when the session opened.
 */

import { For, Show, createSignal, type Accessor, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui/Button";
import { tip } from "@/app/element/tip";
import { getBlockMetaKeyAtom } from "@/app/store/block-atom-cache";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** The agent pane's meta key srv writes the session ids to. */
export const BG_SESSIONS_META_KEY = "agent:bgsessions";

/** The session ids a pane's meta lists (anything that is not a list of text is none). */
export function sessionsIn(meta: MetaType | undefined): string[] {
    const list = (meta as Record<string, unknown> | undefined)?.[BG_SESSIONS_META_KEY];
    return Array.isArray(list) ? list.filter((p): p is string => typeof p === "string" && p !== "") : [];
}

/** The part of an address a person recognises a site by. */
export function siteOf(url: string | undefined): string {
    if (!url) return "";
    try {
        return new URL(url).host || url;
    } catch {
        return url;
    }
}

const Row = (props: { pane: string }): JSX.Element => {
    const url = getBlockMetaKeyAtom(props.pane, "url");
    const title = getBlockMetaKeyAtom(props.pane, "frame:title");
    const [failure, setFailure] = createSignal("");
    const show = async () => {
        setFailure("");
        try {
            await RpcApi.BrowserSessionShowCommand(TabRpcClient, { pane: props.pane });
        } catch (e) {
            setFailure(String((e as Error)?.message ?? e));
        }
    };
    return (
        <div class="bg-sessions-row">
            <span class="bg-sessions-site" {...tip(url() as string | undefined)}>
                {siteOf(url() as string | undefined) || props.pane}
            </span>
            <Show when={title()}>
                <span class="bg-sessions-title">{title() as string}</span>
            </Show>
            <Button density="compact" class="bg-sessions-show" onClick={show} title={t("bgSessions.showTitle")}>
                {t("bgSessions.show")}
            </Button>
            <Show when={failure()}>
                <span class="bg-sessions-failure" role="alert">
                    {t("bgSessions.failed", { why: failure() })}
                </span>
            </Show>
        </div>
    );
};

interface BackgroundSessionsStripProps {
    /** The pane's own block meta, e.g. `block()?.meta`. */
    meta: Accessor<MetaType | undefined>;
}

export const BackgroundSessionsStrip = (props: BackgroundSessionsStripProps): JSX.Element => {
    const panes = () => sessionsIn(props.meta());
    return (
        <Show when={panes().length > 0}>
            <div class="bg-sessions" role="status" aria-live="polite">
                <span class="bg-sessions-heading">{t("bgSessions.heading")}</span>
                <For each={panes()}>{(pane) => <Row pane={pane} />}</For>
            </div>
        </Show>
    );
};

BackgroundSessionsStrip.displayName = "BackgroundSessionsStrip";
