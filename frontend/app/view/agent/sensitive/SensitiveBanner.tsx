// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane's "this will happen in 30 s" banner for a sensitive operation the super agent
 * approved (docs/specs/SPEC_SUPER_AGENT_2026_10_25.md §5). No click is needed to let it
 * proceed; the first button stops it and the second skips the wait, each worded for the
 * operation ("Don't upgrade" / "Upgrade now": `OpSpec`). The words are srv's, shown as text.
 * A vetoed one has no buttons, and stays until srv has recorded the veto.
 *
 * Under them, the operations of which nobody can say whether they happened, until the person has
 * seen it.
 */

import { createSignal, For, onCleanup, type JSX } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { PaneRow } from "../components/PaneRow";
import { countdownText, dropCountdown, secondsLeft, useSensitiveCountdowns } from "./sensitive-pending";
import { useSensitiveNotes } from "./sensitive-unknown";
import { t } from "@/app/i18n/i18n";

/** One row per operation that may have happened or not. It goes when srv says so, so it stays if the answer didn't arrive. */
const SensitiveNotes = (): JSX.Element => {
    const { notes, release } = useSensitiveNotes();
    onCleanup(release);
    const seen = (requestId: string) => {
        RpcApi.SensitiveSeenCommand(TabRpcClient, { request_id: requestId }).catch((e) => console.error("[sensitive] that the note was seen was not recorded:", e));
    };
    return (
        <For each={notes()}>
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
    const [now, setNow] = createSignal(Date.now());
    // By request: one whose answer waits for srv leaves the others' buttons alone.
    const [deciding, setDeciding] = createSignal<readonly string[]>([]);
    const timer = setInterval(() => setNow(Date.now()), 250);
    onCleanup(() => clearInterval(timer));

    const decide = (requestId: string, decision: "veto" | "approve_now") => {
        if (deciding().includes(requestId)) return;
        setDeciding((ids) => [...ids, requestId]);
        RpcApi.SensitiveDecideCommand(TabRpcClient, { request_id: requestId, decision })
            .then((res) => {
                // `too_late`: it has begun or ended. After a veto srv's events say when it is recorded, here as in every pane.
                if (res?.outcome === "too_late") dropCountdown(requestId);
            })
            .catch((e) => console.error("[sensitive] decision failed:", e))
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
                        title={countdownText(c, secondsLeft(c, now()))}
                        wrap
                        actions={c.recording ? [] : [
                            {
                                label: c.cancel_label,
                                title: t("sensitiveBanner.stopTitle"),
                                primary: true,
                                disabled: deciding().includes(c.request_id),
                                onClick: () => decide(c.request_id, "veto"),
                            },
                            {
                                label: c.now_label,
                                title: t("sensitiveBanner.nowTitle"),
                                disabled: deciding().includes(c.request_id),
                                onClick: () => decide(c.request_id, "approve_now"),
                            },
                        ]}
                    />
                )}
            </For>
            <SensitiveNotes />
        </>
    );
};

SensitiveBanner.displayName = "SensitiveBanner";
