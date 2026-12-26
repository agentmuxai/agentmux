// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getApi } from "@/util/app-api";

/**
 * Say that the next window another process opens may come to the front, before asking srv to open one (the
 * file manager): Windows lets only the process in front hand that on, and srv is not it. Best effort: without
 * it the window opens behind the app.
 */
export async function letNextWindowComeForward(): Promise<void> {
    try {
        await getApi()?.allowForeground?.();
    } catch {
        // It opens all the same.
    }
}
