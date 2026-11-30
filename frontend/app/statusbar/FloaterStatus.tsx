// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { blockRoleColor, isLightThemeActive } from "@/app/block/pane-identity";
import { getApi, openFloatingPaneEntriesAtom, type FloatingPaneEntry } from "@/store/global";
import { t } from "@/app/i18n/i18n";
import { Button } from "@/element/ui";
import { makeIconClass } from "@/util/util";
import { createMemo, For, Show, type Accessor, type JSX } from "solid-js";
import { chipLabel, floaterChip, tabCountBadge } from "./floater-chips";
import { readObject } from "./floater-read";

/** One floating pane: the icon and colour of the tab it has selected; a click brings it to the front. */
const FloaterButton = (props: { entry: FloatingPaneEntry; index: Accessor<number> }): JSX.Element => {
    const chip = createMemo(() =>
        floaterChip(readObject, props.entry, props.index(), (meta) => blockRoleColor(meta, isLightThemeActive(), "identity"))
    );
    const raise = () => {
        getApi()
            .focusWindow(props.entry.label)
            .catch((e) => console.warn("[floater-status] couldn't bring the floating pane to the front", e));
    };
    return (
        <Button
            tone="quiet"
            class="status-bar-item clickable floater-chip"
            data-tip={`${chip().name} — ${chip().tabTitle}`}
            aria-label={chipLabel(chip())}
            onClick={raise}
        >
            <i class={`${makeIconClass(chip().icon, true) ?? ""} status-icon`} style={{ color: chip().color }} />
            <Show when={tabCountBadge(chip().tabCount)}>{(count) => <span class="floater-chip-count">{count()}</span>}</Show>
        </Button>
    );
};

/** The floating panes of this instance, whichever window opened them: an icon each, beside the network indicators. */
const FloaterStatus = (): JSX.Element => (
    <Show when={openFloatingPaneEntriesAtom().length > 0}>
        <div class="floater-chips" role="group" aria-label={t("statusBar.floatingPanes")}>
            <For each={openFloatingPaneEntriesAtom()}>{(entry, index) => <FloaterButton entry={entry} index={index} />}</For>
        </div>
    </Show>
);

FloaterStatus.displayName = "FloaterStatus";

export { FloaterStatus };
