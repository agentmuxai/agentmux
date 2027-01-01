// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * DesktopDrivingBar: while an agent may control a native app, its pane says so
 * and offers Stop (docs/specs/SPEC_DESKTOP_DRIVING_2026_10_20.md §5.6).
 *
 * srv publishes the grants in force (`app:desktop`); this shows the ones for
 * this pane. Stop goes to srv the one way it can, through the host
 * (`approvals.stopDesktop`): the agent's grants end and its next action is
 * told so.
 */

import { createSignal, For, Show, type JSX } from "solid-js";

import { desktopGrants, desktopTakeover } from "@/app/block/desktop-requests";
import { clockTime } from "@/app/store/workspace-stop";
import { getApi } from "@/util/app-api";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

export const DesktopDrivingBar = (props: { blockId: string }): JSX.Element => {
    const mine = () => desktopGrants().filter((g) => g.block_id === props.blockId);
    const full = () => {
        const held = desktopTakeover();
        return held?.block_id === props.blockId ? held : null;
    };
    const [error, setError] = createSignal<string | null>(null);
    const stop = async () => {
        try {
            await getApi().approvals.stopDesktop!(props.blockId);
            setError(null);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <Show when={mine().length > 0 || full()}>
            <div class="agent-desktop-bar" role="status" aria-live="polite">
                <span class="agent-desktop-bar-message">
                    <Show when={full()}>
                        {(held) => (
                            <span class="agent-desktop-bar-app is-active">
                                <Rich k="desktopBar.fullControl" params={{ app: held().apps.join(", "), time: clockTime(held().until_ms) }} />
                            </span>
                        )}
                    </Show>
                    <For each={full() ? [] : mine()}>
                        {(g, i) => (
                            <span class="agent-desktop-bar-app" classList={{ "is-active": g.active }}>
                                {i() > 0 ? ", " : ""}
                                <Show
                                    when={g.active}
                                    fallback={<Rich k="desktopBar.mayDrive" params={{ app: g.app }} />}
                                >
                                    <Rich k="desktopBar.driving" params={{ app: g.app }} />
                                </Show>
                            </span>
                        )}
                    </For>
                </span>
                {error() && <span class="agent-desktop-bar-error">{error()}</span>}
                <Button tone="danger" onClick={() => stop()}>
                    {t("desktopBar.stop")}
                </Button>
            </div>
        </Show>
    );
};
