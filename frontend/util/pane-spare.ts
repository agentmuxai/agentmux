// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A floating pane may be wanted: on Windows the host makes its spare window only after such a sign. */
export function wantPaneSpare(): void {
    // No window, no host, or one that keeps no spare (tests, web): nothing to do.
    void globalThis.window?.api?.windows?.wantPaneSpare?.()?.catch?.(() => {});
}
