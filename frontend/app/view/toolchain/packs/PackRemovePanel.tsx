// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Remove this pack?", asked under its card. Keeping what its panes saved is the default. Whether it can be kept is
// srv's to say, from its own record of who signed the pack at install: the window sends only the person's tick, and
// when the answer or what was saved isn't known, it never says there is nothing to lose.

import { createSignal, Show, type JSX } from "solid-js";

import { ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { PackRow } from "./packs-api";

export function PackRemovePanel(props: {
    pack: PackRow;
    /** `alsoDelete`: the person ticked "Delete it too". */
    onRemove: (alsoDelete: boolean) => Promise<void>;
    onCancel: () => void;
}): JSX.Element {
    const [alsoDelete, setAlsoDelete] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    // A damaged pack may come with no panes listed, which says nothing about what they saved.
    const savedNothing = () => props.pack.widgets.length > 0 && props.pack.widgets.every((w) => w.hasData === false);
    const remove = async () => {
        try {
            setError(null);
            await props.onRemove(alsoDelete());
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <ConfirmPanel
            class="pack-remove"
            operatorOnly
            destructive
            title={t("toolchain.packs.remove.title", { name: props.pack.name })}
            confirmLabel={t("toolchain.packs.remove.confirm")}
            cancelLabel={t("toolchain.packs.cancel")}
            onConfirm={remove}
            onCancel={props.onCancel}
        >
            <p>
                {t("toolchain.packs.remove.panes", { names: props.pack.widgets.map((w) => w.name).join(", ") })}
            </p>
            <Show when={!savedNothing()} fallback={<p>{t("toolchain.packs.remove.noData")}</p>}>
                <Show
                    when={props.pack.canKeepData !== false}
                    fallback={<p class="pack-warning">{t("toolchain.packs.remove.dataDeleted")}</p>}
                >
                    <p>{t("toolchain.packs.remove.dataKept")}</p>
                    <label class="pack-also-delete">
                        <input type="checkbox" checked={alsoDelete()} onChange={(e) => setAlsoDelete(e.target.checked)} />{" "}
                        {t("toolchain.packs.remove.alsoDelete")}
                    </label>
                </Show>
            </Show>
            <Show when={error()}>
                <p class="pack-warning" role="alert">
                    {error()}
                </p>
            </Show>
        </ConfirmPanel>
    );
}
