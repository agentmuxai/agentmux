// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Agents on sites, page permissions: the sites where a page may use the camera, the microphone, the
// location or notifications in a pane an agent drives, for good. Over the same state as the grants above
// (agent-site-grants-state.ts); srv keeps the rows apart from them because a camera must not bring
// committing clicks along (crates/srv/src/server/browser_site_permissions.rs).

import { Button, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createSignal, For, Show, type Accessor, type JSX } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { BrowserGrantsResult } from "@/types/rpc/BrowserGrantsResult";
import type { SitePermissionRow } from "@/types/rpc/SitePermissionRow";
import { siteLabel } from "@/app/view/browser/bypass";
import { ago } from "./pinned-senders";
import { originOf } from "./agent-site-grants-model";
import { PERMISSION_LABELS, withKind } from "./agent-site-permissions-model";
import type { AgentSiteGrantsState } from "./agent-site-grants-state";

type Grants = Accessor<BrowserGrantsResult>;

/** `onToggle` may answer whether the change went through: a refused one puts its box back, since the stored list
 *  did not change and nothing else would. */
function KindBoxes(props: {
    kinds: readonly string[];
    on: readonly string[];
    disabled?: boolean;
    label: string;
    onToggle: (kind: string, on: boolean) => void | Promise<boolean>;
}): JSX.Element {
    return (
        <div class="agent-site-grant-powers" role="group" aria-label={props.label}>
            <For each={props.kinds}>
                {(kind) => (
                    <label class="agent-site-grant-power">
                        <input
                            type="checkbox"
                            checked={props.on.includes(kind)}
                            disabled={props.disabled}
                            aria-label={`${PERMISSION_LABELS[kind] ?? kind}: ${props.label}`}
                            onChange={(e) => {
                                const box = e.currentTarget;
                                const want = box.checked;
                                void Promise.resolve(props.onToggle(kind, want)).then((ok) => {
                                    if (ok === false) box.checked = !want;
                                });
                            }}
                        />
                        <span>{PERMISSION_LABELS[kind] ?? kind}</span>
                    </label>
                )}
            </For>
        </div>
    );
}

function PermissionRow(props: { s: AgentSiteGrantsState; d: Grants; row: SitePermissionRow }): JSX.Element {
    const { s, d, row } = props;
    const who = () => t("settingsPermissions.who", { agent: s.nameOfSlug(row.agent), site: siteLabel(row.site) });
    return (
        <li class="agent-site-grant">
            <div class="agent-site-grant-who">
                <span class="agent-site-grant-agent">{s.nameOfSlug(row.agent)}</span>
                <span class="agent-site-grant-site">{siteLabel(row.site)}</span>
                <span class="agent-site-grant-when">{t("settingsPermissions.allowed", { when: ago(Math.floor(row.granted_at_ms / 1000), s.now()) })}</span>
            </div>
            <KindBoxes
                kinds={d().permission_kinds}
                on={row.kinds}
                disabled={s.busy()}
                label={who()}
                onToggle={(kind, on) => {
                    const kinds = withKind(row.kinds, kind, on);
                    // The last one off is a revoke: a row with nothing to use is no row.
                    return s.run(
                        `change what ${s.nameOfSlug(row.agent)} may use`,
                        () =>
                            kinds.length
                                ? RpcApi.BrowserGrantsPermissionSetCommand(TabRpcClient, { agent: row.agent, site: row.site, kinds })
                                : RpcApi.BrowserGrantsPermissionRevokeCommand(TabRpcClient, { id: row.id })
                    );
                }}
            />
            <Button
                disabled={s.busy()}
                aria-label={t("settingsPermissions.revokeAria", { who: who() })}
                onClick={() => s.run("revoke it", () => RpcApi.BrowserGrantsPermissionRevokeCommand(TabRpcClient, { id: row.id }))}
            >
                {t("settingsPermissions.revoke")}
            </Button>
        </li>
    );
}

function AddPermission(props: { s: AgentSiteGrantsState; d: Grants }): JSX.Element {
    const { s, d } = props;
    const [site, setSite] = createSignal("");
    const [kinds, setKinds] = createSignal<string[]>([]);
    const ready = () => !!s.picked() && !!site().trim() && kinds().length > 0 && !s.busy();
    const add = async () => {
        const agent = s.picked();
        if (!agent || !ready()) return;
        // srv replaces a row's kinds with the ones sent, so what this agent already has on the site goes with them.
        const row = d().permissions.find((p) => p.agent.toLowerCase() === agent.slug.toLowerCase() && originOf(p.site) === originOf(site()));
        const all = (row?.kinds ?? []).reduce((have, kind) => withKind(have, kind, true), kinds());
        const ok = await s.run(`let ${s.agentName(agent)} use the page's permissions on ${site().trim()}`, () =>
            RpcApi.BrowserGrantsPermissionSetCommand(TabRpcClient, { agent: agent.slug, site: site().trim(), kinds: all })
        );
        if (ok) {
            setSite("");
            setKinds([]);
        }
    };
    return (
        <div class="agent-site-grants-add">
            <TextInput
                detached
                aria-label={t("settingsPermissions.siteAria")}
                placeholder="meet.example.com"
                value={site()}
                onInput={(e) => setSite(e.currentTarget.value)}
                onKeyDown={(e) => {
                    if (e.key === "Enter") void add();
                }}
            />
            <KindBoxes
                kinds={d().permission_kinds}
                on={kinds()}
                label={t("settingsPermissions.newSite")}
                onToggle={(kind, on) => {
                    setKinds((k) => withKind(k, kind, on));
                }}
            />
            <Button disabled={!ready()} onClick={() => add()}>
                {t("settingsPermissions.allowHere")}
            </Button>
            <Show when={!s.picked()}>
                <span class="setting-devices-empty">{t("settingsPermissions.chooseAbove")}</span>
            </Show>
        </div>
    );
}

/** The page permissions: what shows once the grants have loaded. */
export function PermissionsBody(props: { s: AgentSiteGrantsState; d: Grants }): JSX.Element {
    return (
        <div class="agent-site-permissions">
            <h4 class="agent-site-permissions-title">{t("settingsPermissions.title")}</h4>
            <div class="setting-devices-description">{t("settingsPermissions.description")}</div>
            <div class="setting-devices-description">{t("settingsPermissions.makeAccounts")}</div>
            <Show
                when={props.d().permissions.length > 0}
                fallback={<div class="setting-devices-empty">{t("settingsPermissions.none")}</div>}
            >
                <ul class="agent-site-grants-list" aria-label={t("settingsPermissions.listAria")}>
                    <For each={props.d().permissions}>{(row) => <PermissionRow s={props.s} d={props.d} row={row} />}</For>
                </ul>
            </Show>
            <AddPermission s={props.s} d={props.d} />
        </div>
    );
}
