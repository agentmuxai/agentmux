// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";

/**
 * What a pane's run signed in with when that is not the agent's linked account, as srv notes it at launch in the block's
 * `agent:run_identity` (srv-core `run_identity.rs`). The account chip shows its address, never the linked account's.
 */
export interface RunIdentity {
    source: "cloud_key" | "cloud_sign_in" | "api_key";
    email?: string;
    project?: string;
}

/** How the run signed in, in words, for the chip's hover: "Google Cloud key, project p". */
export function runIdentityHow(run: RunIdentity): string {
    const project = run.project ?? "";
    if (run.source === "cloud_key") return t("composerStrip.runCloudKey", { project });
    if (run.source === "cloud_sign_in") return t("composerStrip.runCloudSignIn", { project });
    return t("composerStrip.runApiKey");
}
