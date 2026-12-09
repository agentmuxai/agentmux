// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Bring Global Memory from…" — shown in Memory → Global on an
 * isolated channel (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.6).
 *
 * An isolated channel keeps its own Global Memory, so testing there
 * can't touch the real one. That also means it starts without the entries
 * people added elsewhere; this offers them, from the other scopes' records,
 * and adds only what this channel lacks. Nothing is shared silently.
 *
 * Renders nothing on a shared channel, or when there's nothing to bring.
 */

import { createSignal, For, onMount, Show, type JSX } from "solid-js";
import { RpcApi, type GlobalMemoryImportSources } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";

/** How a scope is named to the human. */
export function scopeLabel(scope: string): string {
    if (scope === "shared") return t("globalMemory.import.scopeShared");
    if (scope.startsWith("channel:")) return t("globalMemory.import.scopeChannel", { name: scope.slice("channel:".length) });
    return scope;
}

export const GlobalMemoryImportBanner = (props: { onImported?: () => void }): JSX.Element => {
    const [offer, setOffer] = createSignal<GlobalMemoryImportSources | null>(null);
    const [busy, setBusy] = createSignal<number | null>(null);
    const [message, setMessage] = createSignal<string | null>(null);

    const load = () =>
        RpcApi.GlobalMemoryImportSourcesCommand(TabRpcClient)
            .then(setOffer)
            .catch(() => setOffer(null));
    onMount(() => void load());

    const bring = async (index: number) => {
        const o = offer();
        if (!o || busy() !== null) return;
        setBusy(index);
        setMessage(null);
        try {
            const r = await RpcApi.GlobalMemoryImportCommand(TabRpcClient, { list_id: o.list_id, index });
            const added = t("globalMemory.import.added", { count: r.added });
            setMessage(
                r.renamed
                    ? t("globalMemory.import.doneRenamed", { added, renamed: r.renamed })
                    : t("globalMemory.import.done", { added }),
            );
            props.onImported?.();
        } catch (e) {
            setMessage(t("globalMemory.import.failed", { error: String(e) }));
        } finally {
            setBusy(null);
            void load();
        }
    };

    return (
        <Show when={(offer()?.sources.length ?? 0) > 0 || message()}>
            <section class="global-memory-import" aria-label={t("globalMemory.import.aria")}>
                <For each={offer()?.sources ?? []}>
                    {(src) => (
                        <div class="global-memory-import-source">
                            <span class="global-memory-import-text">
                                {t("globalMemory.import.offer", { scope: scopeLabel(src.scope), count: src.missing.length })}{" "}
                                <span class="global-memory-import-names">
                                    {src.missing.map((e) => e.name).join(", ")}
                                </span>
                            </span>
                            <Button
                                class="global-memory-import-button"
                                disabled={busy() !== null}
                                onClick={() => bring(src.index)}
                            >
                                {busy() === src.index ? t("globalMemory.import.bringing") : t("globalMemory.import.bring")}
                            </Button>
                        </div>
                    )}
                </For>
                <Show when={message()}>
                    <p class="global-memory-import-message">{message()}</p>
                </Show>
            </section>
        </Show>
    );
};

GlobalMemoryImportBanner.displayName = "GlobalMemoryImportBanner";
