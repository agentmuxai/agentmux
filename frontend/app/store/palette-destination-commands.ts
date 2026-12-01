// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's entries for the places the deep-link registry names a command for (docs/specs/
 * SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md §4.1): each one's id, label, icon and keywords come from the view's
 * declaration (crates/common/deeplinks/destinations.json), so the palette can't drift from the registry. Every entry
 * reads "Open <name>" in the Open group. Its command id stays the keybinding id, so shortcuts and `UI` command keep
 * working.
 */

import { openViewForPerson } from "@/app/deeplinks/open-view";
import { openableViews, paneViewOf } from "@/app/deeplinks/registry";
import type { DeepLinkView } from "@/app/deeplinks/registry-types";
import { t } from "@/app/i18n/i18n";
import type { CommandEntry } from "@/app/store/command-registry";
import { openPane } from "@/app/store/palette-open-pane";
import { isSingletonView } from "@/app/store/widget-singleton";
import { fireAndForget } from "@/util/util";

/** The palette's group for these entries. */
export const DESTINATION_GROUP = "Open";

/**
 * The entry for `view`: a pane already open is brought forward through the resolver (a person's open from the
 * palette); a view that is no singleton, or Shift, makes a new pane, as the widget bar does.
 */
function destinationCommand(view: DeepLinkView & { command: string }): CommandEntry {
    const pane = paneViewOf(view) ?? view.id;
    return {
        id: view.command,
        get label() {
            return t("deeplinks.palette.open", { name: t(view.labelKey) });
        },
        category: DESTINATION_GROUP,
        icon: view.icon,
        ...(view.keywords?.length ? { keywords: view.keywords.join(" ") } : {}),
        execute: (opts) => {
            if (opts?.forceNew || !isSingletonView(pane)) return openPane({ meta: { view: pane } }, true);
            fireAndForget(() => openViewForPerson(view.id, "palette"));
        },
    };
}

/** One entry per view the registry gives a command, in the registry's order. */
export function destinationCommands(): CommandEntry[] {
    return openableViews()
        .filter((v): v is DeepLinkView & { command: string } => typeof v.command === "string" && paneViewOf(v) !== null)
        .map(destinationCommand);
}
