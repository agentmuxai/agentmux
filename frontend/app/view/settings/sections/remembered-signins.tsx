// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Remembered sign-ins for one browser profile, with Forget. The control is
// marked so an agent's query cannot press it. A first use is not remembered
// and does not appear.

import { createSignal, For, onMount, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { getApi } from "@/util/app-api";

export type RememberedSignin = {
    profile: string;
    origin: string;
    realm: string;
    proxy: boolean;
    masked_username: string;
};

function rowsOf(data: { signins?: RememberedSignin[] } | null | undefined): RememberedSignin[] {
    return Array.isArray(data?.signins) ? data.signins : [];
}

function askRemembered(args: {
    forget?: boolean;
    profile?: string;
    origin?: string;
    realm?: string;
    proxy?: boolean;
}): Promise<{ signins?: RememberedSignin[] }> {
    const ask = getApi().approvals.rememberedSignins;
    if (!ask) return Promise.reject(new Error());
    return ask(args);
}

/** Every remembered sign-in. An empty answer is no list, not a failure. */
export async function loadRemembered(): Promise<RememberedSignin[]> {
    return rowsOf(await askRemembered({}));
}

/** Forget one remembered yes and return the list that remains. */
export async function forgetRemembered(row: RememberedSignin): Promise<RememberedSignin[]> {
    return rowsOf(
        await askRemembered({
            forget: true,
            profile: row.profile,
            origin: row.origin,
            realm: row.realm,
            proxy: row.proxy,
        }),
    );
}

function siteLine(row: RememberedSignin): string {
    return row.realm
        ? t("settings.browser.remembered.says", { origin: row.origin, realm: row.realm })
        : t("settings.browser.remembered.originOnly", { origin: row.origin });
}

/** The remembered yeses for `profile` (`personal` or `profile:<id>`). */
export function RememberedSignins(props: { profile: string; name: string }): JSX.Element {
    const [rows, setRows] = createSignal<RememberedSignin[]>([]);
    const [error, setError] = createSignal<string | null>(null);
    const mine = () => rows().filter((row) => row.profile === props.profile);

    onMount(() => {
        void loadRemembered()
            .then(setRows)
            .catch(() => setRows([]));
    });

    const forget = (row: RememberedSignin) => {
        setError(null);
        void forgetRemembered(row)
            .then(setRows)
            .catch(() => setError(t("settings.browser.remembered.failed")));
    };

    return (
        <Show when={mine().length > 0}>
            <div class="browser-remembered" data-operator-only="" role="group" aria-label={t("settings.browser.remembered.list", { name: props.name })}>
                <For each={mine()}>
                    {(row) => (
                        <div class="browser-remembered-row">
                            <span>{siteLine(row)}</span>
                            <span class="browser-remembered-meta">{t("settings.browser.remembered.account", { user: row.masked_username })}</span>
                            <Show when={row.proxy}>
                                <span class="browser-remembered-meta">{t("settings.browser.remembered.proxy")}</span>
                            </Show>
                            <Button tone="quiet" onClick={() => forget(row)}>
                                {t("settings.browser.remembered.forget")}
                            </Button>
                        </div>
                    )}
                </For>
                <Show when={error()}>
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                </Show>
            </div>
        </Show>
    );
}
