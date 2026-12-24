// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Remove this pack?", asked under its card. Keeping what its panes saved is the default, and is offered only for a
// pack whose maker can be told apart: otherwise anyone's pack of the same name could read it later.

import { createSignal, Show, type JSX } from "solid-js";

import { ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { canKeepData } from "./pack-words";
import type { PackRow } from "./packs-api";

export function PackRemovePanel(props: {
    pack: PackRow;
    onRemove: (deleteData: boolean) => Promise<void>;
    onCancel: () => void;
}): JSX.Element {
    const [alsoDelete, setAlsoDelete] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const hasData = () => props.pack.widgets.some((w) => w.hasData);
    const remove = async () => {
        try {
            setError(null);
            await props.onRemove(!canKeepData(props.pack) || alsoDelete());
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
            <Show
                when={canKeepData(props.pack)}
                fallback={<p class="pack-warning">{t("toolchain.packs.remove.dataDeleted")}</p>}
            >
                <Show when={hasData()} fallback={<p>{t("toolchain.packs.remove.noData")}</p>}>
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
