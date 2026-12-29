// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane's "this will happen in 30 s" banner for a sensitive operation the super agent
 * approved (docs/specs/SPEC_SUPER_AGENT_2026_10_25.md §5). No click is needed to let it
 * proceed; the first button stops it and the second skips the wait, each worded for the
 * operation ("Don't upgrade" / "Upgrade now": `OpSpec`). The words are srv's, shown as text.
 * A vetoed one has no buttons, and stays until srv has recorded the veto.
 *
 * The rows stand at the bottom of the pane, so one that goes or loses its buttons moves the ones above it down, under the
 * person's mouse. The button that skips the wait does nothing until the rows have stood still for a moment, so the second
 * click of a double click never approves another request. The one that stops it always works: an extra veto is the safe mistake.
 *
 * Under them, the operations of which nobody can say whether they happened, until the person has
 * seen it.
 */

import { createComputed, createMemo, createSignal, For, on, onCleanup, type JSX } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { PaneRow } from "../components/PaneRow";
import { countdownText, dropCountdown, secondsLeft, useSensitiveCountdowns } from "./sensitive-pending";
import { useSensitiveNotes, type SensitiveNote } from "./sensitive-unknown";
import { t } from "@/app/i18n/i18n";

/** How long the rows must have stood still before "do it now" can be pressed: longer than a double click. */
const SETTLE_MS = 800;

/** One row per operation that may have happened or not. It goes when srv says so, so it stays if the answer didn't arrive. */
const SensitiveNotes = (props: { notes: SensitiveNote[] }): JSX.Element => {
    const seen = (requestId: string) => {
        RpcApi.SensitiveSeenCommand(TabRpcClient, { request_id: requestId }).catch((e) => console.error("[sensitive] that the note was seen was not recorded:", e));
    };
    return (
        <For each={props.notes}>
            {(n) => (
                <PaneRow
                    operatorOnly
                    sigil="?"
                    accent="error"
                    title={n.text}
                    actions={[{ label: t("sensitiveBanner.seenLabel"), title: t("sensitiveBanner.seenTitle"), onClick: () => seen(n.request_id) }]}
                />
            )}
        </For>
    );
};

export const SensitiveBanner = (): JSX.Element => {
    const { open, release } = useSensitiveCountdowns();
    onCleanup(release);
    const { notes, release: releaseNotes } = useSensitiveNotes();
    onCleanup(releaseNotes);
    // By request: the line that says a press did not get through.
    const [lost, setLost] = createSignal<Readonly<Record<string, string>>>({});
    // Which rows there are, which have buttons and which say a press was lost: srv repeating what is shown moves nothing.
    const rows = createMemo(() =>
        JSON.stringify([open().map((c) => [c.request_id, c.recording, !!lost()[c.request_id]]), notes().map((n) => n.request_id)])
    );
    let movedAt = 0;
    createComputed(on(rows, () => (movedAt = performance.now())));
    const [now, setNow] = createSignal(Date.now());
    // By request: one whose answer waits for srv leaves the others' buttons alone.
    const [deciding, setDeciding] = createSignal<readonly string[]>([]);
    const timer = setInterval(() => setNow(Date.now()), 250);
    onCleanup(() => clearInterval(timer));

    const decide = (requestId: string, decision: "veto" | "approve_now", label: string) => {
        if (deciding().includes(requestId)) return;
        setDeciding((ids) => [...ids, requestId]);
        setLost(({ [requestId]: _gone, ...rest }) => rest);
        RpcApi.SensitiveDecideCommand(TabRpcClient, { request_id: requestId, decision })
            .then((res) => {
                // `too_late`: it has begun or ended. After a veto srv's events say when it is recorded, here as in every pane.
                if (res?.outcome === "too_late") dropCountdown(requestId);
            })
            .catch((e) => {
                console.error("[sensitive] decision failed:", e);
                const reason = e instanceof Error ? e.message : String(e);
                setLost((all) => ({ ...all, [requestId]: t("countdown.didNotGoThrough", { action: label, reason }) }));
            })
            .finally(() => setDeciding((ids) => ids.filter((id) => id !== requestId)));
    };

    return (
        <>
            <For each={open()}>
                {(c) => (
                    <PaneRow
                        operatorOnly
                        sigil="⏻"
                        accent="error"
                        title={[countdownText(c, secondsLeft(c, now())), lost()[c.request_id]].filter(Boolean).join(" ")}
                        wrap
                        actions={c.recording ? [] : [
                            {
                                label: c.cancel_label,
                                title: t("sensitiveBanner.stopTitle"),
                                primary: true,
                                disabled: deciding().includes(c.request_id),
                                onClick: () => decide(c.request_id, "veto", c.cancel_label),
                            },
                            {
                                label: c.now_label,
                                title: t("sensitiveBanner.nowTitle"),
                                disabled: deciding().includes(c.request_id),
                                onClick: () => {
                                    if (performance.now() - movedAt >= SETTLE_MS) decide(c.request_id, "approve_now", c.now_label);
                                },
                            },
                        ]}
                    />
                )}
            </For>
            <SensitiveNotes notes={notes()} />
        </>
    );
};

SensitiveBanner.displayName = "SensitiveBanner";
