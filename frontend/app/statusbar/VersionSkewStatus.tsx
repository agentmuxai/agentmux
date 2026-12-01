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

const VersionSkewStatus = (): JSX.Element => (
    <Show when={versionSkew()}>
        {(srv) => (
            <StatusChip
                onClick={() => getApi().reloadWindow()}
                data-tip={`This window is version ${UI_VERSION}; the backend is ${srv()}. Click to reload; if this stays, restart AgentMux.`}
                aria-label={`Backend is version ${srv()}: reload`}
            >
                <span class="status-icon" style={{ color: "var(--warning-text-color)" }}>
                    ⟳
                </span>
                <span style={{ color: "var(--warning-text-color)" }}>Reload for {srv()}</span>
            </StatusChip>
        )}
    </Show>
);

VersionSkewStatus.displayName = "VersionSkewStatus";

export { VersionSkewStatus };
