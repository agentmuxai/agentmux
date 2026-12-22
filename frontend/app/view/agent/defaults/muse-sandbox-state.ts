// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether Muse Code's Windows sandbox has been set up on this computer, read from the read-only
 * `muse sandbox windows check` (key=value lines on stdout). Only Windows has a setup to be done; elsewhere there is
 * nothing to read.
 *
 * "Set up" is claimed only on positive evidence: a `status=` line that is neither `setup_required` nor a failure word,
 * and every readiness line the check prints true. The ready output itself was never seen (the one machine checked is
 * not set up), so the readiness lines decide. Anything else, including output that is not the check's, is "unknown",
 * and the notice then asks as before.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export type MuseSandboxState = "ready" | "setup_required" | "unknown";

const READINESS_KEYS = ["sandbox_users_ready", "capabilities_ready"];

function valuesOf(output: string): Map<string, string> {
    const values = new Map<string, string>();
    for (const line of output.split(/\r?\n/)) {
        const eq = line.indexOf("=");
        if (eq > 0) values.set(line.slice(0, eq).trim(), line.slice(eq + 1).trim());
    }
    return values;
}

/** The state the output of `muse sandbox windows check` says. */
export function parseMuseSandboxState(output: string): MuseSandboxState {
    const values = valuesOf(output);
    if (values.get("status") === "setup_required") return "setup_required";
    const status = values.get("status");
    if (status === undefined || /error|fail|unavailable|unsupported/i.test(status)) return "unknown";
    // The network rules count only when the check says they are required.
    const needed = values.get("restricted_network_required") === "true" ? [...READINESS_KEYS, "wfp_ready"] : READINESS_KEYS;
    return needed.every((k) => values.get(k) === "true") ? "ready" : "unknown";
}

/**
 * Ask the installed Muse for the state, without installing it: no Muse yet, a check that fails or one that is not
 * understood all read "unknown". Never throws.
 */
export async function readMuseSandboxState(): Promise<MuseSandboxState> {
    try {
        const found = await RpcApi.ResolveCliCommand(
            TabRpcClient,
            { provider_id: "muse", cli_command: "muse", npm_package: "", pinned_version: "", windows_install_command: "", unix_install_command: "", block_id: "" },
            { timeout: 12000 },
        );
        const checked = await RpcApi.CheckCliAuthCommand(
            TabRpcClient,
            { cli_path: found.cli_path, auth_check_args: ["sandbox", "windows", "check"], auth_env: {} },
            { timeout: 15000 },
        );
        return parseMuseSandboxState(checked.raw_output);
    } catch {
        return "unknown";
    }
}
