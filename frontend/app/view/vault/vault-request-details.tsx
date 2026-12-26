// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What tells two requests with one name apart: the plain details the agent gave for the entry (a login's site and user
// name), under the request in the person's card and in the Vault pane's list. Never a value. A site is shown with its
// host whole, here and in the form, with what is wrong with it in words.

import { For, Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { CLIP, siteShown } from "./vault-clip";
import { vaultKind } from "./vault-kinds";
import { OriginText, OriginWarnings } from "./vault-origin";
import { Clipped } from "./vault-use-question";

/** A site an agent asks an entry for, before the person answers. */
export function AskedSite(props: { value: string; label: string }): JSX.Element {
    const shown = () => siteShown(props.value);
    const address = () => (props.value.includes("://") ? props.value : `https://${props.value}`);
    return (
        <>
            <span {...tip(shown() === props.value ? undefined : props.value)}>
                <OriginText value={shown()} />
            </span>
            <OriginWarnings value={address()} context={{ label: props.label }} />
        </>
    );
}

/** The kind's own fields the request fills in, in the form's order and under the form's names. */
export function RequestDetails(props: { request: VaultRequest }): JSX.Element {
    const given = () => (vaultKind(props.request.kind)?.fields ?? []).filter((f) => props.request.fields?.[f.name]);
    return (
        <For each={given()}>
            {(f) => (
                <div class="vault-request-detail">
                    <span class="warden-manager-dim">{f.label}</span>{" "}
                    <Show when={f.name === "site"} fallback={<Clipped text={props.request.fields![f.name]} max={CLIP.secret} />}>
                        <AskedSite value={props.request.fields![f.name]} label={props.request.label} />
                    </Show>
                </div>
            )}
        </For>
    );
}
