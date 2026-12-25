// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What tells two requests with one name apart: the plain details the agent gave for the entry (a login's site and user
// name), under the request in the person's card and in the Vault pane's list. Never a value.

import { For, type JSX } from "solid-js";

import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { CLIP } from "./vault-clip";
import { vaultKind } from "./vault-kinds";
import { Clipped } from "./vault-use-question";

/** The kind's own fields the request fills in, in the form's order and under the form's names. */
export function RequestDetails(props: { request: VaultRequest }): JSX.Element {
    const given = () => (vaultKind(props.request.kind)?.fields ?? []).filter((f) => props.request.fields?.[f.name]);
    return (
        <For each={given()}>
            {(f) => (
                <div class="vault-request-detail">
                    <span class="warden-manager-dim">{f.label}</span> <Clipped text={props.request.fields![f.name]} max={CLIP.secret} />
                </div>
            )}
        </For>
    );
}
