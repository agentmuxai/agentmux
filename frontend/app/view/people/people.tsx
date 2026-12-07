// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// People module barrel: its native pane tab manifest. Its code loads with the first People pane (people-instance.tsx).
// Swarm is your agents; People is your humans: the persons, the conversations with them (Chat,
// the Chat spec) and, later, the messengers.

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";

/** People as a native pane tab. Not a singleton: several at once are several panes, each showing one conversation or person. */
export const peoplePaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "people",
    label: "People",
    icon: "users",
    defaultColor: "cyan",
    // Applies `term:zoom` as CSS zoom; the pane fills edge to edge and the composer takes the keys.
    capabilities: { paneZoom: {}, noPadding: true, acceptsInput: true },
    members: ["liveTitle"],
    // The pane and the parts it is given (the People section, a person's page) load together, on the first pane.
    load: async () => {
        const [instance, parts] = await Promise.all([import("./people-instance"), import("./people-parts")]);
        parts.registerPeopleParts();
        return instance;
    },
});
