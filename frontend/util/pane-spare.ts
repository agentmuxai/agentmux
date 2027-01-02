// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A floating pane may be wanted: on Windows the host makes its spare window only after such a sign. */
export function wantPaneSpare(): void {
    // No host, or one that has no spare (tests, web): nothing to do.
    void window.api?.windows?.wantPaneSpare?.()?.catch?.(() => {});
}
