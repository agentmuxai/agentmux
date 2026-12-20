// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's view as palette commands: "Agent view: Full / Standard / Replies / Follow
 * default" act on the focused agent pane (docs/specs/SPEC_AGENT_PANE_VERBOSITY_MODES_2026_10_29.md
 * §4.5). They are available only while an agent pane is focused.
 */

import { t } from "@/app/i18n/i18n";
import { commandRegistry } from "@/app/store/command-registry";
import { getFocusedBlockId } from "@/app/store/block-component-registry";
import { agentViewControls } from "./agent-view-controls";
import { messagesControlsFor, messagesEnabled, setMessagesEnabled } from "./messages/messages-state";
import { registerMessageJumpCommands } from "./message-jump-commands";
import { searchControlsFor } from "./search/search-bridge";
import { PRESET_LABEL, PRESET_NAMES } from "./virtualization/verbosity";
import { registerWatermarkCommands } from "./watermark/watermark-commands";

export function registerAgentViewCommands(): () => void {
    const focused = () => agentViewControls(getFocusedBlockId());
    const offs = [
        // The third way into the find bar, with Ctrl+F and the header magnifier: the same open (search/search-bridge.ts).
        commandRegistry.register({
            id: "agent:search:open",
            keyOf: "pane:find",
            get label() {
                return t("agentSearchBar.find");
            },
            category: "Agent",
            icon: "magnifying-glass",
            keywords: "find search conversation transcript messages ctrl f",
            when: () => searchControlsFor(getFocusedBlockId()) !== undefined,
            execute: () => searchControlsFor(getFocusedBlockId())?.open(),
        }),
        commandRegistry.register({
            id: "agent:view:open",
            get label() {
                return t("agentViewCommands.open");
            },
            category: "Agent",
            icon: "eye",
            keywords: "verbosity verbose show hide thinking tool calls jekts replies standard full",
            when: () => focused() !== undefined,
            execute: () => focused()?.setPopoverOpen(true),
        }),
    ];
    // Agent watermark: Off / Subtle / Strong (watermark/), then the person-message jump commands.
    offs.push(registerWatermarkCommands(), registerMessageJumpCommands());
    offs.push(...PRESET_NAMES.map((name) =>
        commandRegistry.register({
            id: `agent:view:${name}`,
            get label() {
                return t("agentViewCommands.preset", { preset: PRESET_LABEL[name] });
            },
            category: "Agent",
            icon: "eye",
            keywords: "verbosity verbose show hide thinking tool calls jekts replies standard full",
            when: () => focused() !== undefined,
            execute: () => focused()?.setPreset(name),
        }),
    ));
    offs.push(
        commandRegistry.register({
            id: "agent:view:follow-default",
            get label() {
                return t("agentViewCommands.followDefault");
            },
            category: "Agent",
            icon: "eye",
            keywords: "verbosity verbose show hide reset",
            when: () => focused() !== undefined,
            execute: () => focused()?.followDefault(),
        }),
    );
    // The Messages panel over the conversation (messages/): on, closed, until a person hides it for the pane; the
    // button in the pane's header opens and closes it.
    offs.push(
        commandRegistry.register({
            id: "agent:messages:show",
            get label() {
                return t("agentViewCommands.showMessages");
            },
            category: "Agent",
            icon: "inbox",
            keywords: "agent messages jekts incoming panel side inbox",
            when: () => focused() !== undefined && !messagesEnabled(getFocusedBlockId()),
            execute: () => setMessagesEnabled(getFocusedBlockId(), true),
        }),
        // The header button opens the panel with a click; the palette opens it too.
        commandRegistry.register({
            id: "agent:messages:open",
            get label() {
                return t("agentViewCommands.openMessages");
            },
            category: "Agent",
            icon: "inbox",
            keywords: "agent messages jekts incoming panel overlay open inbox",
            when: () => {
                const c = messagesControlsFor(getFocusedBlockId());
                return focused() !== undefined && !!c && c.state().enabled && !c.state().open;
            },
            execute: () => messagesControlsFor(getFocusedBlockId())?.patch({ open: true }),
        }),
        commandRegistry.register({
            id: "agent:messages:hide",
            get label() {
                return t("agentViewCommands.hideMessages");
            },
            category: "Agent",
            icon: "inbox",
            keywords: "agent messages jekts incoming panel side inbox",
            when: () => focused() !== undefined && messagesEnabled(getFocusedBlockId()),
            execute: () => setMessagesEnabled(getFocusedBlockId(), false),
        }),
    );
    return () => offs.forEach((off) => off());
}
