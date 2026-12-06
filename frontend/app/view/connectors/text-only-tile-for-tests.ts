// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Test helper for Connectors' text-only path: a tile with no way to connect, for an agent that signs in inside its own
// pane. The catalog has none since xAI got Grok Build's browser sign-in, so the tests of that path make xAI one.

import { SERVICE_CATALOG } from "@/app/view/accounts/accounts-catalog";

/** Makes the xAI tile text-only; the returned function puts it back. */
export function makeXaiTextOnly(): () => void {
    const tile = SERVICE_CATALOG.find((t) => t.id === "xai");
    if (!tile) throw new Error("the catalog has no xAI tile");
    const { authModes, signIn } = tile;
    tile.authModes = [];
    tile.signIn = undefined;
    return () => {
        tile.authModes = authModes;
        tile.signIn = signIn;
    };
}
