// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Covers a closing agent pane with its shutdown log (§5.5): what srv stopped,
 * line by line, until the pane leaves the layout. A failed close keeps the
 * pane and offers to try again.
 */

import { For, onCleanup, Show } from "solid-js";
import { Button } from "@/app/element/ui";
import { atoms } from "@/store/global";
import * as MOS from "@/store/mos";
import { closeWithShutdownLog } from "./close-with-log";
import { endShutdownLog, shutdownLogFor, visibleShutdownLines } from "./shutdown-log";
import "./ShutdownOverlay.scss";
import { t } from "@/app/i18n/i18n";
import { claimForBlock } from "@/util/pane-claim";

/** The tab the block is in: its parent, or else this window's tab (the one
 *  showing it, since its overlay is being clicked). */
function tabOf(blockId: string): string {
    const parent = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.parentoref ?? "";
    return parent.startsWith("tab:") ? parent.slice(4) : atoms.staticTabId();
}

export function ShutdownOverlay(props: { blockId: string; agentName?: string }) {
    // The pane unmounts when srv's `delete` action removes it: stop listening.
    const logIsMine = claimForBlock("shutdown-log", props.blockId);
    onCleanup(() => logIsMine() && endShutdownLog(props.blockId));
    const log = () => shutdownLogFor(props.blockId);
    const view = () => visibleShutdownLines(log()?.lines ?? []);

    // Same path as the pane ×, so a rejection shows here again rather than
    // leaving "Shutting down…" up for good (ReAgent P1 on #3784).
    const retry = () => {
        const id = props.blockId;
        endShutdownLog(id);
        void closeWithShutdownLog(tabOf(id), [id], () => true);
    };

    return (
        <Show when={log()}>
            {(l) => (
                <div class="agent-shutdown-overlay" role="status" aria-live="polite">
                    <div class="agent-shutdown-overlay__panel">
                        <div class="agent-shutdown-overlay__title">
                            {l().error ? t("shutdownOverlay.failed") : t("shutdownOverlay.shuttingDown", { name: props.agentName || t("shutdownOverlay.agentFallback") })}
                        </div>
                        <Show when={view().more > 0}>
                            <div class="agent-shutdown-overlay__line agent-shutdown-overlay__more">
                                {t("shutdownOverlay.more", { n: view().more })}
                            </div>
                        </Show>
                        <For each={view().shown}>
                            {(line) => (
                                <div
                                    class="agent-shutdown-overlay__line"
                                    classList={{ "agent-shutdown-overlay__line--error": line.step === "error" }}
                                >
                                    {line.text}
                                </div>
                            )}
                        </For>
                        <Show when={l().error}>
                            <div class="agent-shutdown-overlay__actions">
                                <Button onClick={() => endShutdownLog(props.blockId)}>{t("shutdownOverlay.keepOpen")}</Button>
                                <Button tone="danger" onClick={retry}>
                                    {t("shutdownOverlay.tryAgain")}
                                </Button>
                            </div>
                        </Show>
                    </div>
                </div>
            )}
        </Show>
    );
}
