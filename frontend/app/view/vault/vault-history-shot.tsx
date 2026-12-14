// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The picture a sign-in step left, shown inside its History row when the person asks for it: one masked screenshot of
// the pane, kept on this computer for 30 days and read back only here.

import { createSignal, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { errorText } from "./vault-action";
import { loadAuditShot } from "./vault-store";

export function HistoryShot(props: { file: string }): JSX.Element {
    const [src, setSrc] = createSignal<string | null>(null);
    const [open, setOpen] = createSignal(false);
    const [problem, setProblem] = createSignal<string | null>(null);
    const read = async () => {
        try {
            setSrc(`data:image/png;base64,${await loadAuditShot(props.file)}`);
        } catch (e) {
            setProblem(errorText(e));
        }
    };
    const toggle = () => {
        if (open()) return setOpen(false);
        setOpen(true);
        if (!src() && !problem()) void read();
    };
    return (
        <div class="vault-history-shot">
            <Button density="compact" pressed={open()} onClick={toggle}>
                {open() ? t("vault.history.shotHide") : t("vault.history.shot")}
            </Button>
            <Show when={open()}>
                <Show when={src()} fallback={<div class="warden-manager-dim">{problem() ? t("vault.history.shotGone") : t("vault.history.loading")}</div>}>
                    <img class="vault-history-shot-image" src={src() ?? ""} alt={t("vault.history.shotAlt")} />
                </Show>
            </Show>
        </div>
    );
}
