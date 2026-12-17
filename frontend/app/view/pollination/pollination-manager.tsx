// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Mind pane's Pollination section. #50184 builds the tab's real content into this slot; until it lands, the tab
// says that Pollination is off and what turning it on will do.

import type { JSX } from "solid-js";
import { PaneBody, PaneScroll } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/global";
import "./pollination-manager.scss";

export function PollinationManager(): JSX.Element {
    const enabled = () => getSettingsKeyAtom("pollination:enabled")() === true;
    return (
        <PaneBody class="pollination-manager">
            <PaneScroll>
                <p class="pollination-off">{enabled() ? t("memory.pollination.on") : t("memory.pollination.off")}</p>
            </PaneScroll>
        </PaneBody>
    );
}

PollinationManager.displayName = "PollinationManager";
