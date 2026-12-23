// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Shown when the backend reports a different version than this UI's
// (app/store/srv-info.ts): one of them was updated under the other, and a
// reload brings the UI in line. Except in a cloud workspace older than the page:
// a reload brings the same page back, and the workspace takes the new version
// at its next start, so it says that instead.

import { getApi } from "@/util/app-api";
import { srvInfo, UI_VERSION, versionSkew } from "@/app/store/srv-info";
import { compareVersions } from "@/app/view/agent/providers/version-drift";
import { StatusChip } from "./StatusChip";
import { Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

/**
 * Whether this is a cloud workspace on an older version than the page. Read from the report the version itself came from, so
 * both hold through a reconnect.
 */
const oldWorkspace = (): boolean => {
    const srv = srvInfo();
    return srv?.caps["update.who"] === "cloud" && compareVersions(srv.version, UI_VERSION) < 0;
};

const ReloadChip = (props: { srv: string }): JSX.Element => (
    <StatusChip
        onClick={() => getApi().reloadWindow()}
        data-tip={t("versionSkew.tip", { ui: UI_VERSION, backend: props.srv })}
        aria-label={t("versionSkew.aria", { backend: props.srv })}
    >
        <span class="status-icon" style={{ color: "var(--warning-text-color)" }}>
            ⟳
        </span>
        <span style={{ color: "var(--warning-text-color)" }}>{t("versionSkew.label", { backend: props.srv })}</span>
    </StatusChip>
);

const VersionSkewStatus = (): JSX.Element => (
    <Show when={versionSkew()}>
        {(srv) => (
            <Show when={oldWorkspace()} fallback={<ReloadChip srv={srv()} />}>
                <div class="status-bar-item" data-tip={t("versionSkew.workspaceTip", { ui: UI_VERSION, backend: srv() })}>
                    <span style={{ color: "var(--warning-text-color)" }}>{t("versionSkew.workspace")}</span>
                </div>
            </Show>
        )}
    </Show>
);

VersionSkewStatus.displayName = "VersionSkewStatus";

export { VersionSkewStatus };
