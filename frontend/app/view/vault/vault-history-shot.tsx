// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The picture a sign-in step left, shown under its History row when the person asks for it: one masked screenshot of
// the pane, kept on this computer for 30 days and read back only here.

import { createSignal, Show, type Accessor, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { errorText } from "./vault-action";
import { loadAuditShot } from "./vault-store";

/** One row's picture: whether it is shown, and what was read of it. */
export interface HistoryShotState {
    open: Accessor<boolean>;
    src: Accessor<string | null>;
    problem: Accessor<string | null>;
    toggle: () => void;
}

export function createHistoryShot(file: Accessor<string>): HistoryShotState {
    const [src, setSrc] = createSignal<string | null>(null);
    const [open, setOpen] = createSignal(false);
    const [problem, setProblem] = createSignal<string | null>(null);
    const read = async () => {
        try {
            setSrc(`data:image/png;base64,${await loadAuditShot(file())}`);
        } catch (e) {
            setProblem(errorText(e));
        }
    };
    const toggle = () => {
        if (open()) return setOpen(false);
        setOpen(true);
        if (!src() && !problem()) void read();
    };
    return { open, src, problem, toggle };
}

export function HistoryShotButton(props: { shot: HistoryShotState }): JSX.Element {
    return (
        <div class="vault-history-shot">
            <Button density="compact" pressed={props.shot.open()} onClick={props.shot.toggle}>
                {props.shot.open() ? t("vault.history.shotHide") : t("vault.history.shot")}
            </Button>
        </div>
    );
}

export function HistoryShotPicture(props: { shot: HistoryShotState }): JSX.Element {
    return (
        <div class="vault-history-shot-wide">
            <Show when={props.shot.src()} fallback={<div class="warden-manager-dim">{props.shot.problem() ? t("vault.history.shotGone") : t("vault.history.loading")}</div>}>
                <img class="vault-history-shot-image" src={props.shot.src() ?? ""} alt={t("vault.history.shotAlt")} />
            </Show>
        </div>
    );
}
