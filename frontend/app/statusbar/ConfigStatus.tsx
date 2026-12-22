// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openModal } from "@/app/store/modalmodel";
import { MessageModal } from "@/app/modals/messagemodal";
import { ConfigErrorMessage } from "@/app/window/system-status";
import { atoms } from "@/store/global";
import { Show, type JSX } from "solid-js";
import { StatusChip } from "./StatusChip";
import { t } from "@/app/i18n/i18n";

const ConfigStatus = (): JSX.Element => {
    const fullConfig = atoms.fullConfigAtom;

    const handleClick = () => {
        openModal(MessageModal, { children: <ConfigErrorMessage /> });
    };

    return (
        <Show when={fullConfig()?.configerrors != null && fullConfig().configerrors.length > 0}>
            <StatusChip onClick={handleClick} data-tip={t("configStatus.tip")} aria-label={t("configStatus.aria")}>
                <span class="status-icon" style={{ color: "var(--error-text-color)" }}>
                    ⚠
                </span>
                <span style={{ color: "var(--error-text-color)" }}>{t("configStatus.label")}</span>
            </StatusChip>
        </Show>
    );
};

ConfigStatus.displayName = "ConfigStatus";

export { ConfigStatus };
