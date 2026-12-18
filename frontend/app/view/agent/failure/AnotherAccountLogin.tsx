// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { JSX } from "solid-js";
import { ProviderLoginPanel } from "@/app/view/accounts/ProviderLoginPanel";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import { PROVIDERS, resolveProviderAlias } from "../providers";
import { addAnotherBrand } from "../providers/add-another-account";

/**
 * The composer's "Sign in with another account…": the in-app sign-in of the agent's provider (Claude's by default) with no agent to link, so
 * it mints a new account, then hands its id back for the agent to switch to
 * (SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md §3.2). Opened with `openPaneModal`, so it
 * covers the agent's pane only (SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md row 1).
 */
export function AnotherAccountLogin(props: PaneRequestProps & { onSignedIn: (accountId: string) => void; providerId?: string }): JSX.Element {
    // The provider's own sign-in panel (Claude's for an agent with no provider named, as before).
    const providerId = () => resolveProviderAlias(props.providerId ?? "claude");
    const provider = () => (providerId() === "claude" ? undefined : PROVIDERS[providerId()]);
    return <ProviderLoginPanel onClose={props.close} onSignedIn={props.onSignedIn} scope="pane" provider={provider()} brand={addAnotherBrand(providerId())} />;
}
