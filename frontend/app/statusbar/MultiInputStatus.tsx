// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { shortcutFor } from "@/app/keybindings";
import { isTermMultiInput, setIsTermMultiInput } from "@/store/global";
import { Show, type JSX } from "solid-js";
import { StatusChip } from "./StatusChip";
import { t } from "@/app/i18n/i18n";

/**
 * "Type into all terminals" is on: what you type in the focused terminal pane
 * goes to every shell terminal pane in the window. One mode for the whole
 * window, so it shows here once rather than in every terminal's header.
 * Click to turn it off.
 */
const MultiInputStatus = (): JSX.Element => {
    const tip = () => {
        const keys = shortcutFor("term:multiInput");
        return keys ? t("multiInput.tipKeys", { keys }) : t("multiInput.tip");
    };
    return (
        <Show when={isTermMultiInput()}>
            <StatusChip onClick={() => setIsTermMultiInput(false)} data-tip={tip()} aria-label={tip()}>
                <i class="fa-solid fa-keyboard status-icon" style={{ color: "var(--warning-text-color)" }} />
                <span style={{ color: "var(--warning-text-color)" }}>{t("multiInput.label")}</span>
            </StatusChip>
        </Show>
    );
};

MultiInputStatus.displayName = "MultiInputStatus";

export { MultiInputStatus };
