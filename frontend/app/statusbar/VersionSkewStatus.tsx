// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Shown when the backend reports a different version than this UI's
// (app/store/srv-info.ts): one of them was updated under the other, and a
// reload brings the UI in line.

import { getApi } from "@/util/app-api";
import { UI_VERSION, versionSkew } from "@/app/store/srv-info";
import { StatusChip } from "./StatusChip";
import { Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

const VersionSkewStatus = (): JSX.Element => (
    <Show when={versionSkew()}>
        {(srv) => (
            <StatusChip
                onClick={() => getApi().reloadWindow()}
                data-tip={t("versionSkew.tip", { ui: UI_VERSION, backend: srv() })}
                aria-label={t("versionSkew.aria", { backend: srv() })}
            >
                <span class="status-icon" style={{ color: "var(--warning-text-color)" }}>
                    ⟳
                </span>
                <span style={{ color: "var(--warning-text-color)" }}>{t("versionSkew.label", { backend: srv() })}</span>
            </StatusChip>
        )}
    </Show>
);

VersionSkewStatus.displayName = "VersionSkewStatus";

export { VersionSkewStatus };
