// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The built-in pane tab types, registered through the ONE pane-tab registry
// (`pane-tab-registry.ts`, Pane Tab contract v1 Phase 2 —
// docs/specs/SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §3/§4). To add a view:
// register its manifest below — block.tsx, blockutil.tsx and
// pane-leaf-chrome.tsx read everything from the registry. Labels and icons
// reproduce the tables they replace exactly; a view with none there keeps
// the defaults (its name, a square).

import { browserPaneTab } from "@/app/view/browser/browser";
import { connectorsPaneTab } from "@/app/view/connectors/connectors";
import { dronePaneTab } from "@/app/view/drone/drone";
import { editorPaneTab } from "@/app/view/editor/editor";
import { filesPaneTab } from "@/app/view/files/files";
import { identityPaneTab } from "@/app/view/identity/identity-pane";
import { shortcutsPaneTab } from "@/app/view/shortcuts/shortcuts";
import { memoryPaneTab } from "@/app/view/memory/memory";
import { settingsPaneTab } from "@/app/view/settings/settings";
import { atlasPaneTab } from "@/app/view/atlas/atlas";
import { swarmPaneTab } from "@/app/view/swarm/swarm";
import { peoplePaneTab } from "@/app/view/people/people";
import { kanbanPaneTab } from "@/app/view/kanban/kanban";
import { factoryPaneTab } from "@/app/view/factory/factory";
import { sysinfoPaneTab } from "@/app/view/sysinfo/sysinfo";
import { toolchainPaneTab } from "@/app/view/toolchain/toolchain";
import { towerPaneTab } from "@/app/view/tower/tower";
import { vaultPaneTab } from "@/app/view/vault/vault";
import { auditPaneTab } from "@/app/view/audit/audit";
import { moveInPaneTab } from "@/app/view/move-in/move-in";
import { helpPaneTab } from "@/view/helpview/helpview";
import { terminalPaneTab } from "@/view/term/term";
import { agentPaneTabManifest } from "@/app/view/agent/agent-manifest";
import { getPaneTab, registerPaneTab } from "@/app/store/pane-tab-registry";

const builtins = [
    // Keep-alive (term, agent, browser, editor): remounting would lose real
    // state — the PTY/xterm instance, the parsed agent document, the page
    // (scroll, form input), the editor's cursor and undo. Agent per
    // SPEC_AGENT_PANE_TAB_KEEPALIVE_2026_09_18.md; browser and editor per the
    // repo owner's decision, SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §5.
    terminalPaneTab, // native — Phase 2c (keep-alive)
    agentPaneTabManifest, // native — Phase 2c (keep-alive)
    browserPaneTab, // native — Phase 2c (keep-alive, native surface)
    editorPaneTab, // native — Phase 2c (keep-alive, zoom base 13)
    // Keep-alive so its scroll and selection survive a pane-tab switch
    // (SPEC_FILE_BROWSER_PANE_2026_10_01.md §6.2).
    filesPaneTab, // native (keep-alive)
    // Native (create(ctx)) — Phase 2c. "cpuplot" is the same view under an
    // older name.
    sysinfoPaneTab("sysinfo"),
    sysinfoPaneTab("cpuplot"),
    helpPaneTab, // native (create(ctx)) — the Phase 2b pilot
    shortcutsPaneTab, // native — Phase 2c (no header)
    swarmPaneTab, // native — Phase 2c
    kanbanPaneTab, // native — out of the Swarm (#9670)
    factoryPaneTab, // native — the factory as one read-only live graph
    peoplePaneTab, // native: the persons and Chat's conversations (not a singleton)
    atlasPaneTab, // native — the Swarm's agents as a map
    identityPaneTab, // native — Phase 2c
    dronePaneTab, // native — Phase 2c (keeps the "workflows" and "warden" aliases)
    vaultPaneTab, // native — was Warden's Vault section
    auditPaneTab, // native — was Warden's Audit section
    toolchainPaneTab, // native — Phase 2c
    towerPaneTab, // native: the read-only task manager
    connectorsPaneTab, // native: Accounts, MCP servers, Remotes
    memoryPaneTab, // native: Global, Personal, Skills, Bundles
    settingsPaneTab, // native — Phase 2c
    moveInPaneTab, // native: the Move in dry run over the person's other agent tools
];
const unregisterBuiltins = builtins.map(registerPaneTab);
// A hot reload re-runs this module but not the registry; without this the
// re-registration would throw "already registered".
import.meta.hot?.dispose(() => unregisterBuiltins.forEach((unregister) => unregister()));
