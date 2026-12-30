// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the two-tier AgentPicker layout
 * (SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md — Phase 1).
 *
 * Covered:
 *  - the card grid (the "New Agent" tier) only renders
 *    definitions with `is_seeded === 1` — user-owned agents go to the
 *    `MyAgentsList` sibling above the grid (mocked in this file).
 *  - clicking a template card opens its new-agent panel under the row.
 *  - creating the agent there fires `launchAgentDefinition` with the
 *    picked bindings.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentDefinition } from "@/app/store/rpc-api";
import type { AgentViewModel } from "../agent-model";

const clipboard = vi.hoisted(() => ({ writeText: vi.fn(async () => {}), readText: vi.fn(async () => "") }));
vi.mock("@/util/clipboard", () => clipboard);

vi.mock("@/app/store/rpc-api", () => {
    const RpcApi = {
        // Default resolved values keep the picker's mount-time RPC
        // calls from hanging when an individual test forgets to set
        // a fresh `.mockResolvedValue`. Tests override the
        // ListAgentDefinitions stub in `beforeEach`.
        ListAgentDefinitionsCommand: vi.fn().mockResolvedValue([]),
        ListRecentSessionsCommand: vi.fn().mockResolvedValue([]),
        ListNamedAgentsCommand: vi.fn().mockResolvedValue([]),
        InstallCheckCommand: vi.fn().mockResolvedValue({ installed: true, version: null }),
        ResolvePrereqsCommand: vi.fn().mockResolvedValue({ results: [] }),
        // Backs `resolveEffectiveLaunchProvider`'s bound-bundle resolution
        // (#2594) — resolves to `undefined` by default so existing tests
        // (none of whose agent fixtures set `memory_id`) never even
        // trigger the fetch; the drift-regression tests below set their
        // own `.mockResolvedValue`.
        GetBundleCommand: vi.fn().mockResolvedValue(undefined),
        // `{}` is what the server actually sends when there is no snapshot —
        // both fields are omitted, never null. See AgentSessionReadResult.
        AgentSessionReadCommand: vi.fn().mockResolvedValue({}),
        AgentSessionArchiveCommand: vi.fn().mockResolvedValue({}),
        AgentDefCreateFromTemplateCommand: vi.fn().mockResolvedValue({
            definition_id: "new-def",
            identity_id: "",
            memory_id: "",
            slug: "new-def-slug",
        }),
        // Phase 2 (Q2 Decision Y) — hide templates.
        AgentDefHideCommand: vi.fn().mockResolvedValue({ ok: true }),
        AgentDefUnhideCommand: vi.fn().mockResolvedValue({ ok: true }),
        AgentDefListHiddenTemplatesCommand: vi.fn().mockResolvedValue([]),
        ListBundlesCommand: vi.fn().mockResolvedValue([]),
        // Fork flow (#2721 Phase 1 — continueSessionId/forkSession wiring).
        ForkAgentDefinitionCommand: vi.fn(),
        CopyForkHistoryCommand: vi.fn().mockResolvedValue({}),
        // A pane that srv held an open for (a shared folder) asks, then opens the agent into itself.
        FolderOverlapCheckCommand: vi.fn().mockResolvedValue({ overlaps: [] }),
        FolderOverlapAcceptCommand: vi.fn().mockResolvedValue({ chosen: true }),
        AgentOpenCommand: vi.fn().mockResolvedValue({}),
        // Not Omarchy unless a test says so.
        OmarchyDetectCommand: vi.fn().mockResolvedValue({ present: false, agents: [] }),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    };
    return { RpcApi };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));


vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: vi.fn(() => () => {}),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

const modalLayerOpen = vi.fn();
const modalLayerReplace = vi.fn();
const modalLayerClose = vi.fn();
vi.mock("@/element/modal-layer", () => ({
    useModalLayer: () => ({
        open: modalLayerOpen,
        replace: modalLayerReplace,
        close: modalLayerClose,
    }),
}));

vi.mock("@/util/platformutil", () => ({
    getPlatform: () => "linux",
}));

const providerMock = vi.hoisted(() => ({
    list: [
        { id: "codex", displayName: "Codex", npmPackage: "@openai/codex-cli", docsUrl: "https://example.test/codex" },
        { id: "grok", displayName: "Grok Build", npmPackage: "", managedInstall: true, docsUrl: "https://example.test/grok" },
    ] as Array<Record<string, unknown>>,
    // Providers a test adds as plain standard harnesses with nothing to install.
    plainIds: [] as string[],
}));

vi.mock("../providers", () => ({
    getProviderList: () => providerMock.list,
    getProvider: (id: string) => {
        if (providerMock.plainIds.includes(id)) {
            return { id, tier: "first_class", npmPackage: null, cliCommand: id, systemPrereqs: [] };
        }
        if (id === "claude") {
            return {
                id: "claude",
                npmPackage: null, // no install needed
                cliCommand: "claude",
                systemPrereqs: [],
            };
        }
        // Recognized and npm-installable (unlike "claude" above) — needed
        // for the #2594 bundle-resolution regression tests below, where
        // the REAL (bundle) provider must require an install check for
        // the fix to be observable at all.
        if (id === "codex") {
            return {
                id: "codex",
                // A string, matching ProviderDefinition (`npmPackage: string`,
                // providers/types.ts). This was an ARRAY until #3350 — which
                // nothing caught, because the only consumer was
                // `!prov.npmPackage || prov.npmPackage.length === 0` and both
                // a 1-element array and a non-empty string satisfy that
                // identically. The moment the value was passed through to an
                // RPC rather than just length-checked, the lie surfaced.
                npmPackage: "@openai/codex-cli",
                cliCommand: "codex",
                systemPrereqs: [{ tool: "git", label: "Git", installUrls: {}, installLinkText: {} }],
            };
        }
        return undefined;
    },
}));

// A Solid component body runs exactly once per mount, so counting calls
// counts mounts — used to pin that an `agents:changed` refetch does NOT
// remount every card (each remount re-ran the default card's autofocus).
const { cardMountSpy } = vi.hoisted(() => ({ cardMountSpy: vi.fn() }));
vi.mock("./AgentCard", () => ({
    AgentCard: (props: any) => (
        cardMountSpy(props.agent.id),
        <button
            data-testid={`agent-card-${props.agent.id}`}
            data-is-template={String(props.agent.is_seeded === 1)}
            data-has-session={String(!!props.hasCurrentSession)}
            data-launching={String(!!props.launching)}
            data-installed={String(props.installed)}
            data-expanded={String(!!props.expanded)}
            data-block-id={props.blockId}
            data-default-focus={String(!!props.defaultFocus)}
            data-title-suffix={props.titleSuffix ?? ""}
            data-disabled={String(!!props.disabled)}
            data-unavailable={props.unavailable ?? ""}
            data-extra-tags={(props.extraTags ?? []).map((t: { id: string }) => t.id).join(",")}
            data-has-ctx-menu={String(typeof props.onContextMenu === "function")}
            onClick={(e) => props.onLaunch(props.agent, e)}
            onContextMenu={(e) => {
                props.onContextMenu?.(props.agent, e);
            }}
        >
            {props.agent.name}
        </button>
    ),
}));

// The new-agent panel has its own tests (AgentCreatePanel.test.tsx); here a
// stub records what the picker hands it, so these tests cover the picker's
// side: which card opens, what launching does, and the busy and re-check
// wiring.
const { panelProps } = vi.hoisted(() => ({ panelProps: { current: null as any } }));
vi.mock("./AgentCreatePanel", () => ({
    AgentCreatePanel: (props: any) => {
        panelProps.current = props;
        return (
            <div
                data-testid="create-panel-stub"
                data-template={props.template.id}
                data-installed={String(props.installed)}
                data-cli-source={props.cliSource ?? ""}
            />
        );
    },
}));

vi.mock("./HiddenTemplatesSection", () => ({
    HiddenTemplatesSection: () => null,
}));

// Hoisted, because vi.mock below reads them before the file's own declarations run.
const { forkSourceRow, forkSourceRowNoSession } = vi.hoisted(() => {
    const forkSourceRow = {
        instance_id: "inst-user-maks",
        instance_name: "Maks",
        definition_id: "user-maks",
        definition_name: "Maks",
        provider: "claude",
        working_directory: "",
        identity_id: "",
        identity_name: "",
        memory_id: "",
        memory_name: "",
        block_id_hint: "",
        session_id: "sid-parent-123",
        preview: "",
        node_count: 0,
        last_active_at: 0,
        has_snapshot: false,
        agent_created_at: 0,
        started_at: 0,
    };
    // reagent's review of PR #2725 — a row whose agent is open but hasn't
    // emitted a CLI session id yet (session_id empty). Forking this must
    // not request a session fork at all (no session to fork from).
    return { forkSourceRow, forkSourceRowNoSession: { ...forkSourceRow, session_id: "" } };
});

vi.mock("./MyAgentsList", () => {
    return {
        MyAgentsList: (props: any) => (
            <div data-testid="my-agents-list-mock" data-name-filter={props.nameFilter?.() ?? ""}>
                {/* Fires the real onFork prop (AgentPicker.tsx's handleFork) with
                    fixed fixture rows — MyAgentsList's own multi-step
                    fork-prompt UI (prompt -> naming -> confirm) is out of scope
                    for this file; this exercises the function under test
                    directly. */}
                <button data-testid="fork-trigger" onClick={() => props.onFork?.(forkSourceRow, "X #2")}>
                    fork
                </button>
                <button data-testid="reattach-trigger" onClick={() => props.onReattach?.(forkSourceRow)}>
                    reattach
                </button>
                <button data-testid="reattach-trigger-never-ran" onClick={() => props.onReattach?.(forkSourceRowNoSession)}>
                    reattach (never ran)
                </button>
                <button
                    data-testid="fork-trigger-no-session"
                    onClick={() => props.onFork?.(forkSourceRowNoSession, "X #2")}
                >
                    fork (no session)
                </button>
            </div>
        ),
    };
});

import { takeOpenedByPerson } from "@/app/store/agent-open-note";
import { invalidateInstallCheck } from "../install-check-cache";
import { AgentPicker } from "./AgentPicker";
import { noteSrvConnectionOpened, onSrvInfo } from "@/app/store/srv-info";

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;

const ts = () => 1_700_000_000_000;

const baseDef = (over: Partial<AgentDefinition>): AgentDefinition =>
    ({
        id: "agent-x",
        slug: "x",
        name: "X",
        icon: "",
        provider: "claude",
        description: "",
        working_directory: "",
        shell: "",
        provider_flags: "",
        auto_start: 0,
        restart_on_crash: 0,
        idle_timeout_minutes: 0,
        created_at: ts(),
        agent_type: "host",
        environment: "local",
        agent_bus_id: "",
        is_seeded: 0,
        ...over,
    }) as AgentDefinition;

const claudeTemplate = baseDef({
    id: "tpl-claude",
    slug: "claude",
    name: "Claude Code",
    is_seeded: 1,
});

const userAgent = baseDef({
    id: "user-maks",
    slug: "maks",
    name: "Maks",
    is_seeded: 0,
});

const makeMockModel = () => ({
    blockId: "blk-1",
    blockAtom: () => ({ meta: {} }),
    nodejsError: null as string | null,
    launchError: null as string | null,
    launchAgentDefinition: vi.fn().mockResolvedValue(undefined),
});

beforeEach(async () => {
    vi.clearAllMocks();
    modalLayerOpen.mockClear();
    modalLayerReplace.mockClear();
    modalLayerClose.mockClear();
    // The install-check cache is module-level; each test starts cold.
    invalidateInstallCheck();
    ({ RpcApi } = await import("@/app/store/rpc-api"));
    vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([claudeTemplate, userAgent]);
    srvHas(forkSourceRow);
});

/** The agent's row as srv has it at the click, whatever the list shows. */
const srvHas = (row: object, degraded: string[] = []) =>
    vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValue({ rows: [row], degraded } as any);

afterEach(() => {
    cleanup();
});

describe("AgentPicker — two-tier layout (Phase 1)", () => {
    it("renders templates section only with is_seeded === 1 cards", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => {
            expect(screen.queryByTestId("agent-card-tpl-claude")).not.toBeNull();
        });
        // Only the template renders as a card. User agents go to
        // MyAgentsList (mocked).
        expect(screen.queryByTestId("agent-card-user-maks")).toBeNull();
    });

    it("offers no template on a harness another has replaced, and keeps the others", async () => {
        const template = (id: string, provider: string) => baseDef({ id, slug: id, name: id, provider, is_seeded: 1 });
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([
            template("tpl-claude", "claude"),
            template("tpl-gemini", "gemini"),
            template("tpl-agy", "agy"),
        ]);
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: true, version: null } as any);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.getByTestId("agent-card-tpl-agy")).toBeTruthy());
        expect(screen.getByTestId("agent-card-tpl-claude")).toBeTruthy();
        expect(screen.queryByTestId("agent-card-tpl-gemini")).toBeNull();
    });

    it("lists the harnesses whose CLI is installed first, each group A to Z", async () => {
        const template = (id: string, provider: string) => baseDef({ id, slug: id, name: id, provider, is_seeded: 1 });
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([
            template("tpl-a", "claude"),
            template("tpl-b", "codex"),
            template("tpl-c", "pi"),
            template("tpl-d", "codex"),
        ]);
        vi.mocked(RpcApi.InstallCheckCommand).mockImplementation(
            async (_client: unknown, req: { providerId: string }) => ({ installed: req.providerId === "codex", version: null }) as any
        );
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const order = () =>
            [...screen.getByTestId("agent-templates-list").querySelectorAll("[data-testid^='agent-card-']")].map((el) =>
                el.getAttribute("data-testid")!.replace("agent-card-", "")
            );
        await waitFor(() => expect(order()).toEqual(["tpl-b", "tpl-d", "tpl-a", "tpl-c"]));
    });

    it("renders the 'New Agent' section header", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const header = await screen.findByTestId("agent-templates-header");
        expect(header).toHaveTextContent("New Agent");
    });

    // #2594 follow-up: harness-vs-model explanation in the new-agent pane.
    it("renders the harness-vs-model explanatory hint under the templates header", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const hint = await screen.findByTestId("agent-templates-hint");
        expect(hint).toHaveTextContent("harness");
        expect(hint).toHaveTextContent("model");
        // Regression guard: a JSX line break directly after a </strong>
        // closing tag drops the whitespace entirely instead of preserving
        // it, rendering "model" and "it" concatenated as "modelit" — a
        // substring check for "model" alone doesn't catch this (it's
        // still a substring of "modelit"). Assert the exact word boundary
        // instead.
        expect(hint.textContent).toContain("software factory");
        expect(hint.textContent).toContain("the brain that drives it");
        expect(hint.textContent).not.toMatch(/model[a-z]/i);
        expect(hint.querySelectorAll("li")).toHaveLength(2);
        expect(hint.querySelector("strong")?.textContent).toBe("software factory");
        expect(hint.textContent).not.toContain("**");
    });

    it("says the user is the operator, and what leaders, specialists and workers are", async () => {
        render(() => <AgentPicker model={makeMockModel() as any} />);
        const roles = await screen.findByTestId("agent-templates-roles");
        expect(roles.textContent).toContain("You are the operator: you decide what gets done.");
        expect([...roles.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
            "Your foreman is the agent you work with: it takes what you ask for and hands it to the leaders.",
            "A leader runs a group of agents and gives out the work.",
            "A worker takes one task at a time.",
            "A specialist looks after one area, such as releases or design.",
            "A tester tries the work before it ships.",
            "A steward looks after one computer: its disk space, its updates and its agents.",
        ]);
        expect(roles.textContent).toContain(
            "Ask your foreman first, before you do anything by hand. Nearly everything can be done by asking: setting up drones, setting up the org chart, working on the Kanban, assigning tasks, creating new agents, even building out the whole organization.",
        );
        expect(roles.textContent).toContain("You can still talk to any agent directly.");
        expect([...roles.querySelectorAll("strong")].map((el) => el.textContent)).toEqual([
            "operator",
            "foreman",
            "leader",
            "worker",
            "specialist",
            "tester",
            "steward",
            "Ask your foreman first",
        ]);
    });

    it("says AgentMux keeps its own copy of every harness, with no exceptions to link", async () => {
        render(() => <AgentPicker model={makeMockModel() as any} />);
        const note = await screen.findByTestId("agent-templates-managed-note");
        expect(note.textContent).toContain("its own copy of each harness");
        expect(note.textContent).toContain('switch on "Use my own installed harness" for it in Toolchain.');
        expect(note.textContent).toContain("login and settings are kept");
        expect(note.textContent).toContain("a start-at-login entry, if you switch it on");
        expect(note.textContent).toContain("A native agent works with your account's permissions");
        expect(note.textContent).not.toContain("exceptions");
        expect(note.querySelectorAll("a")).toHaveLength(0);
        expect(note.querySelectorAll("ul")).toHaveLength(2);
        expect(note.querySelectorAll("li")).toHaveLength(4);
        expect(note.textContent).not.toContain("**");
    });

    // What AgentMux does outside its own folders depends on the system its server runs on (not the page's) and on
    // whether it is the desktop app or Headless: only what is true there is listed.
    const START = "a start-at-login entry, if you switch it on";
    const SERVICE = "a background service that starts AgentMux for you, if setup added one";
    const PATH = "the agentmux command on your PATH";
    const PACKAGE = "the agentmux command on your PATH, with a package install";
    const BREW = "the agentmux command on your PATH, with a Homebrew install";
    const PAIR = "optional pairing with your other computers";
    const PAIR_ASKS = `${PAIR} (your system may ask about it)`;

    it.each([
        ["a server that has not said", null, null, [START, PAIR]],
        ["the desktop app on Windows", "win32", "desktop", [START, PAIR_ASKS]],
        ["the desktop app on macOS", "darwin", "desktop", [BREW, START, PAIR_ASKS]],
        ["the desktop app on Linux", "linux", "desktop", [PACKAGE, START, PAIR]],
        ["Headless on Windows", "win32", "headless", [PATH, SERVICE, PAIR_ASKS]],
        ["Headless on macOS", "darwin", "headless", [PATH, SERVICE, PAIR_ASKS]],
        ["Headless on Linux", "linux", "headless", [PATH, SERVICE, PAIR]],
        ["AgentMux Web, where nothing is installed", "linux", "web", []],
    ])("lists what AgentMux does outside its folders for %s", async (_name, platform, serverKind, lines) => {
        noteSrvConnectionOpened();
        if (platform) onSrvInfo({ version: "1.0.0", platform, serverKind: serverKind! });
        render(() => <AgentPicker model={makeMockModel() as any} />);
        const note = await screen.findByTestId("agent-templates-managed-note");
        const outside = note.querySelector('[data-testid="agent-templates-outside"]');
        expect([...(outside?.querySelectorAll("li") ?? [])].map((li) => li.textContent)).toEqual(lines);
        const sentence = "What it does outside them is what you choose or what the installer sets up:";
        expect(note.textContent).toContain("AgentMux keeps its files in its own folders.");
        expect(note.textContent?.includes(sentence)).toBe(lines.length > 0);
        noteSrvConnectionOpened();
    });

    it("a click on a template opens its panel below it, and a second click closes it", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);

        const panel = await screen.findByTestId("create-panel-stub");
        expect(panel.dataset.template).toBe("tpl-claude");
        expect(card.dataset.expanded).toBe("true");
        // No modal any more, and nothing launches until the panel creates the agent.
        expect(modalLayerOpen).not.toHaveBeenCalled();
        expect(model.launchAgentDefinition).not.toHaveBeenCalled();

        fireEvent.click(card);
        await waitFor(() => expect(screen.queryByTestId("create-panel-stub")).toBeNull());
        expect(card.dataset.expanded).toBe("false");
    });

    it("keeps the panel open while it creates an agent", async () => {
        render(() => <AgentPicker model={makeMockModel() as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");

        panelProps.current.onBusyChange(true);
        fireEvent.click(card);
        expect(panelProps.current.onClose()).toBe(false);
        expect(screen.queryByTestId("create-panel-stub")).not.toBeNull();

        panelProps.current.onBusyChange(false);
        expect(panelProps.current.onClose()).toBe(true);
        await waitFor(() => expect(screen.queryByTestId("create-panel-stub")).toBeNull());
    });

    it("template card suppresses the '+ New session' pill", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        expect(card.getAttribute("data-has-session")).toBe("false");
    });

    // Phase 2 (Q2 Decision Y — hide templates).
    it("right-click on a template card opens the Hide menu at the pointer", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        // The mock card forwards the onContextMenu down so the picker sees the right-click.
        expect(card.getAttribute("data-has-ctx-menu")).toBe("true");
        fireEvent.contextMenu(card);
        const items = await screen.findAllByRole("menuitem");
        expect(items).toHaveLength(1);
        expect(items[0].textContent).toContain("Hide template");
        expect(items[0].textContent).toContain("Claude Code");
        expect(screen.getByRole("menu").classList.contains("ui-menu")).toBe(true);
    });

    it("right-click on a card with words selected offers to copy them", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        window.getSelection()!.selectAllChildren(card);
        const words = window.getSelection()!.toString();
        fireEvent.contextMenu(card);
        const items = await screen.findAllByRole("menuitem");
        expect(items.map((i) => i.textContent)).toEqual([expect.stringContaining("Copy"), expect.stringContaining("Hide template")]);
        fireEvent.click(items[0]);
        expect(clipboard.writeText).toHaveBeenCalledWith(words);
        window.getSelection()!.removeAllRanges();
    });

    it("picking Hide fires AgentDefHideCommand with the template id and closes the menu", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.contextMenu(card);
        fireEvent.click(await screen.findByRole("menuitem"));
        await waitFor(() => expect(RpcApi.AgentDefHideCommand).toHaveBeenCalledTimes(1));
        expect(screen.queryByRole("menu")).toBeNull();
        const call = vi.mocked(RpcApi.AgentDefHideCommand).mock.calls[0];
        expect(call[1]).toEqual({ definition_id: "tpl-claude" });
    });

    it("templates tier never renders hidden templates (filter happens server-side)", async () => {
        const model = makeMockModel();
        // Backend filters out hidden rows by default — simulate by
        // returning only the visible template.
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([
            // Hidden template absent — server already excluded it.
            userAgent,
        ]);
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => {
            // No template card renders because no template was
            // returned by ListAgents.
            expect(screen.queryByTestId("agent-card-tpl-claude")).toBeNull();
        });
    });

    it("user-owned agents never get a Hide context menu (they go to MyAgentsList)", async () => {
        const model = makeMockModel();
        // Only user-owned in the templates tier shouldn't happen by
        // design — the picker partitions on is_seeded === 1. But
        // assert the negative case: only template cards expose the
        // ctx-menu handler. (User-owned rows are mocked out via
        // MyAgentsList.)
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => {
            expect(screen.queryByTestId("agent-card-tpl-claude")).not.toBeNull();
        });
        // user-maks isn't in the templates tier — its card never
        // renders here, so the contextMenu would have no surface to
        // attach to.
        expect(screen.queryByTestId("agent-card-user-maks")).toBeNull();
    });

    it("launching the agent the panel created carries the picked bindings", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");

        // The form always supplies a runtime and a model; the stub and the
        // launch override must carry them rather than fall back (#1576, #2594).
        await panelProps.current.onCreated({
            definitionId: "new-def-id",
            identityId: "id-work",
            memoryId: "mem-notes",
            name: "Mary",
            agentType: "container",
            model: "opus",
            slug: "mary-2",
        });
        expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1);
        const [stubAgent, overrides] = model.launchAgentDefinition.mock.calls[0];
        expect(stubAgent.id).toBe("new-def-id");
        expect(stubAgent.name).toBe("Mary");
        expect(stubAgent.is_seeded).toBe(0);
        expect(stubAgent.parent_id).toBe("tpl-claude");
        // #3573: the slug the backend assigned the new row, not one
        // derived from the name ("Mary" would give "mary").
        expect(stubAgent.slug).toBe("mary-2");
        // The chosen runtime is threaded onto both the stub definition
        // and the launch override (not read from the template's type).
        expect(stubAgent.agent_type).toBe("container");
        expect(overrides.agentType).toBe("container");
        expect(overrides.environment).toBe("docker");
        expect(overrides.accountId).toBe("id-work");
        expect(overrides.bundleId).toBe("mem-notes");
        expect(overrides.instanceName).toBe("Mary");
        expect(overrides.continueOfInstanceId).toBeUndefined();
        expect(overrides.model).toBe("opus");
    });

    // Identity M4b-3 follow-up (#3585): an aborted launch shows the
    // "Launch aborted" notice, and a later launch that did not abort clears
    // it instead of leaving it up.
    it("shows the launch-aborted notice, and clears it after a later launch that did not abort", async () => {
        const model = makeMockModel();
        model.launchAgentDefinition
            .mockImplementationOnce(async () => {
                model.launchError = "Could not record this launch, so it was not started: db locked";
                return false;
            })
            .mockImplementationOnce(async () => true);
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");
        const created = {
            definitionId: "new-def-id",
            identityId: "id-work",
            memoryId: "mem-notes",
            name: "Mary",
            agentType: "host",
            model: "opus",
            slug: "mary",
        };

        await panelProps.current.onCreated(created);
        expect(await screen.findByText("Launch aborted")).toBeTruthy();
        expect(screen.getByText(/db locked/)).toBeTruthy();
        expect(model.launchError).toBeNull();

        await panelProps.current.onCreated(created);
        await waitFor(() => expect(screen.queryByText("Launch aborted")).toBeNull());
    });

    it("closes the panel and drops the draft once the agent exists, even when its launch stops short", async () => {
        const model = makeMockModel();
        // A missing Node.js: the launch returns without throwing.
        model.launchAgentDefinition.mockImplementationOnce(async () => {
            model.nodejsError = "Node.js isn't installed";
            return false;
        });
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");
        const draft = panelProps.current.draft;
        draft.setName("Mary");

        await panelProps.current.onCreated({
            definitionId: "new-def-id",
            identityId: "id-work",
            memoryId: "mem-notes",
            name: "Mary",
            agentType: "host",
            model: "opus",
            slug: "mary",
        });
        await waitFor(() => expect(screen.queryByTestId("create-panel-stub")).toBeNull());
        expect(await screen.findByText(/Node.js isn't installed/)).toBeTruthy();

        // Opening the card again starts from an empty draft.
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");
        expect(panelProps.current.draft).not.toBe(draft);
        expect(panelProps.current.draft.name()).toBe("");
    });

    it("omits the model override when the form supplied none (harness has no models list)", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        fireEvent.click(card);
        await screen.findByTestId("create-panel-stub");

        await panelProps.current.onCreated({
            definitionId: "new-def-id",
            identityId: "id-work",
            memoryId: "mem-notes",
            name: "Mary",
            agentType: "host",
            model: "",
            slug: "mary",
        });
        const [, overrides] = model.launchAgentDefinition.mock.calls[0];
        expect(overrides.model).toBeUndefined();
    });

    // #2721 Phase 1 — forking used to clone only the agent *definition* and
    // start a brand-new conversation, silently dropping the whole point of
    // a fork (the parent's history). continueSessionId + forkSession are
    // what makes launchAgentDefinition append --fork-session so the new
    // block resumes-then-diverges instead of starting fresh.
    it("handleFork carries the parent session forward via continueSessionId + forkSession", async () => {
        const forkedDef = baseDef({ id: "forked-def", slug: "x-2", name: "X #2", parent_id: "user-maks" });
        vi.mocked(RpcApi.ForkAgentDefinitionCommand).mockResolvedValue(forkedDef);

        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const forkTrigger = await screen.findByTestId("fork-trigger");
        fireEvent.click(forkTrigger);

        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        expect(RpcApi.ForkAgentDefinitionCommand).toHaveBeenCalledWith(
            {},
            // Said before the fork is made, so srv can make nothing when the history could not follow.
            { source_id: "user-maks", branch_label: "X #2", carries_history: true }
        );
        const [launchedDef, overrides] = model.launchAgentDefinition.mock.calls[0];
        expect(launchedDef.id).toBe("forked-def");
        expect(overrides.continueSessionId).toBe("sid-parent-123");
        expect(overrides.forkSession).toBe(true);
    });

    it("handleFork says in the pane why the history wasn't copied", async () => {
        const forkedDef = baseDef({ id: "forked-def", slug: "x-2", name: "X #2", parent_id: "user-maks" });
        vi.mocked(RpcApi.ForkAgentDefinitionCommand).mockResolvedValue(forkedDef);
        vi.mocked(RpcApi.CopyForkHistoryCommand).mockRejectedValueOnce(new Error("KEYRING_LOCKED: The keyring is locked. Unlock it first, then fork."));

        const model = makeMockModel();
        model.launchAgentDefinition.mockResolvedValue(true);
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("fork-trigger"));

        await waitFor(() =>
            expect(RpcApi.SetMetaCommand).toHaveBeenCalledWith(expect.anything(), {
                oref: `block:${model.blockId}`,
                meta: { "quickfork:historyNotCopied": { agentId: "forked-def", reason: "The keyring is locked. Unlock it first, then fork." } },
            })
        );
    });

    it("a fork held for a shared folder still says in the pane why the history wasn't copied, after Go ahead", async () => {
        const forkedDef = baseDef({ id: "forked-def", slug: "x-2", name: "X #2", parent_id: "user-maks" });
        vi.mocked(RpcApi.ForkAgentDefinitionCommand).mockResolvedValue(forkedDef);
        vi.mocked(RpcApi.CopyForkHistoryCommand).mockRejectedValueOnce(new Error("KEYRING_LOCKED: The keyring is locked. Unlock it first, then fork."));

        const model = makeMockModel() as ReturnType<typeof makeMockModel> & { sharedFolder?: unknown };
        model.launchAgentDefinition.mockImplementationOnce(async (agent: AgentDefinition, overrides: unknown) => {
            model.sharedFolder = {
                hostName: agent.name,
                overlaps: [{ host_id: agent.id, host_name: agent.name, container_id: "c1", container_name: "Aria", folder: "/w" }],
                launch: { agent, overrides },
            };
            return false;
        });
        model.launchAgentDefinition.mockResolvedValue(true);
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("fork-trigger"));
        fireEvent.click(await screen.findByRole("button", { name: /go ahead/i }));

        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(2));
        expect(RpcApi.SetMetaCommand).toHaveBeenCalledWith(expect.anything(), {
            oref: `block:${model.blockId}`,
            meta: { "quickfork:historyNotCopied": { agentId: "forked-def", reason: "The keyring is locked. Unlock it first, then fork." } },
        });
    });

    // reagent's review of PR #2725 — a row whose agent hasn't emitted a
    // CLI session id yet must not request a session fork at all (nothing
    // to fork from); omitting both fields lets launchAgentDefinition fall
    // back to its normal fresh-start defaults instead of forcing a bare
    // --fork-session with no session, or a false "forkSession: true" that
    // implies a carryover that can't actually happen.
    it("handleFork omits continueSessionId/forkSession when the row has no session id yet", async () => {
        const forkedDef = baseDef({ id: "forked-def", slug: "x-2", name: "X #2", parent_id: "user-maks" });
        vi.mocked(RpcApi.ForkAgentDefinitionCommand).mockResolvedValue(forkedDef);

        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const forkTrigger = await screen.findByTestId("fork-trigger-no-session");
        fireEvent.click(forkTrigger);

        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        const [, overrides] = model.launchAgentDefinition.mock.calls[0];
        expect(overrides.continueSessionId).toBeUndefined();
        expect(overrides.forkSession).toBeUndefined();
        expect(vi.mocked(RpcApi.ForkAgentDefinitionCommand).mock.calls[0][1]).not.toHaveProperty("carries_history");
    });

    // Resuming a stopped agent from My Agents is the person opening it: the agent opens with its update.
    it("handleReattach notes the open for the agent it resumes", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("reattach-trigger"));

        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        expect(takeOpenedByPerson("user-maks")).toBe(true);
    });

    it("handleReattach opens an agent with no saved folder where srv has run it, not in a new folder; a fork still gets its own", async () => {
        vi.mocked(RpcApi.ForkAgentDefinitionCommand).mockResolvedValue(baseDef({ id: "forked-def", name: "X #2", parent_id: "user-maks" }));
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("reattach-trigger"));
        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        expect(model.launchAgentDefinition.mock.calls[0][1].workDirOverride).toBe("~/.agentmux/agents/maks");

        fireEvent.click(await screen.findByTestId("fork-trigger"));
        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(2));
        expect(model.launchAgentDefinition.mock.calls[1][1].workDirOverride).toBeUndefined();
    });

    it("handleReattach goes on where srv has the agent now, not where a list from before its first run has it", async () => {
        srvHas({ ...forkSourceRow, working_directory: "/home/u/agents/maks", session_id: "sid-now", block_id_hint: "blk-9" });
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("reattach-trigger-never-ran"));
        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        const [, overrides] = model.launchAgentDefinition.mock.calls[0];
        expect([overrides.workDirOverride, overrides.continueSessionId]).toEqual(["/home/u/agents/maks", "sid-now"]);
        expect(RpcApi.ListRecentSessionsCommand).toHaveBeenCalledWith({}, { definition_id: "user-maks" });
    });

    it.each([
        ["srv does not answer", () => vi.mocked(RpcApi.ListRecentSessionsCommand).mockRejectedValue(new Error("no answer")), "no answer"],
        ["srv could not read whether it has run", () => srvHas(forkSourceRowNoSession, ["transcript"]), "transcript"],
        ["the agent is gone", () => vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValue({ rows: [], degraded: [] }), "no longer in the list"],
    ])("handleReattach starts nothing and says so when %s", async (_when, arrange, says) => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const trigger = await screen.findByTestId("reattach-trigger-never-ran");
        takeOpenedByPerson("user-maks"); // what an earlier test left
        arrange();
        fireEvent.click(trigger);
        expect(await screen.findByText(new RegExp(`Maks was not opened.*${says}`))).toBeTruthy();
        expect(model.launchAgentDefinition).not.toHaveBeenCalled();
        expect(takeOpenedByPerson("user-maks")).toBe(false);
    });

    it("handleReattach lets an agent that never ran get a folder of its own", async () => {
        srvHas(forkSourceRowNoSession);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("reattach-trigger-never-ran"));
        await waitFor(() => expect(model.launchAgentDefinition).toHaveBeenCalledTimes(1));
        expect(model.launchAgentDefinition.mock.calls[0][1].workDirOverride).toBeUndefined();
    });

    // #2594 — AgentPicker's install-check/prereq-probe/cache-invalidation
    // sites used to read `agent.provider` directly instead of resolving
    // through the agent's bound bundle, the same "gate vs. actual launch
    // can disagree" risk class #2592/#2596 fixed for the credential gate
    // and the since-removed launch modal. These pin the fix at each
    // remaining live site.
    // An agent with no provider of its own takes its bundle's
    // (SPEC_AGENT_BUNDLE_FORMAT_V0_3_2026_10_05.md §3.1); these pin that the
    // picker resolves through that path (#2594).
    describe("resolves the provider through resolveEffectiveLaunchProvider", () => {
        // Stale `.provider` column ("claude", not npm-installable) vs. the
        // REAL bundle provider ("codex", npm-installable + has a system
        // prereq) — chosen so the two providers behave differently enough
        // that reading the wrong one is observable (no RPC call at all
        // under the bug, vs. a real call with the fix).
        const driftedTemplate = baseDef({
            id: "tpl-drift",
            slug: "drift",
            name: "Drifted Template",
            is_seeded: 1,
            provider: "",
            memory_id: "mem-drift",
        });

        beforeEach(() => {
            vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([driftedTemplate]);
            vi.mocked(RpcApi.GetBundleCommand).mockResolvedValue({ provider: "codex" } as any);
        });

        it("checks install state against the bundle's provider, not the drifted column", async () => {
            const model = makeMockModel();
            render(() => <AgentPicker model={model as any} />);
            const card = await screen.findByTestId("agent-card-tpl-drift");
            fireEvent.click(card);

            await waitFor(() => expect(RpcApi.InstallCheckCommand).toHaveBeenCalled());
            const call = vi.mocked(RpcApi.InstallCheckCommand).mock.calls[0][1];
            // npmPackage rides along so the same round-trip can report the
            // installed version for the card's upgrade hint (#3350). The point
            // of this assertion is unchanged: every field must resolve from the
            // EFFECTIVE launch provider (codex), never the drifted column.
            expect(call).toEqual({
                providerId: "codex",
                cliCommand: "codex",
                npmPackage: "@openai/codex-cli",
            });
        });

        it("probes system prereqs against the bundle's provider, not the drifted column", async () => {
            vi.mocked(RpcApi.ResolvePrereqsCommand).mockResolvedValue({
                results: [{ tool: "git", found: false }],
            } as any);
            const model = makeMockModel();
            render(() => <AgentPicker model={model as any} />);
            const card = await screen.findByTestId("agent-card-tpl-drift");
            fireEvent.click(card);
            await screen.findByTestId("create-panel-stub");
            await panelProps.current.probePrereqs(false);

            await waitFor(() => expect(RpcApi.ResolvePrereqsCommand).toHaveBeenCalled());
            const call = vi.mocked(RpcApi.ResolvePrereqsCommand).mock.calls[0][1];
            expect(call).toEqual({ tools: ["git"] });
        });

        it("re-checks the drifted agent's CLI through the resolved provider once the panel has installed it", async () => {
            vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: false, version: null, path: null, source: null });
            const model = makeMockModel();
            render(() => <AgentPicker model={model as any} />);
            const card = await screen.findByTestId("agent-card-tpl-drift");
            await waitFor(() => expect(card.dataset.installed).toBe("false"));
            fireEvent.click(card);
            const panel = await screen.findByTestId("create-panel-stub");
            expect(panel.dataset.installed).toBe("false");

            // The panel's install finished: the backend now finds the CLI.
            vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: true, version: null, path: null, source: null });
            await panelProps.current.recheckInstalled();
            await waitFor(() => expect(card.dataset.installed).toBe("true"));
            // Asked for the RESOLVED provider (codex), not the drifted column (claude).
            const asked = vi.mocked(RpcApi.InstallCheckCommand).mock.calls.map((c) => c[1].providerId);
            expect(asked.every((id) => id === "codex")).toBe(true);
            expect(screen.getByTestId("create-panel-stub").dataset.installed).toBe("true");
        });
    });
});

// ANALYSIS_NEW_WINDOW_TAB_LATENCY_2026_09_30: the mount-time
// install check used to re-run for every still-pending agent each time one
// answer came back, ~700 calls for ~37 agents on every new window tab.
describe("AgentPicker — every harness in one standard list", () => {
    const template = (id: string, provider: string) => baseDef({ id, slug: id, name: id, provider, is_seeded: 1 });
    const cardsInList = () =>
        [...(screen.queryByTestId("agent-templates-list")?.querySelectorAll("[data-testid^='agent-card-']") ?? [])].map((el) =>
            el.getAttribute("data-testid")!.replace("agent-card-", "")
        );

    beforeEach(() => {
        providerMock.plainIds = ["opencode", "pi"];
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([
            template("tpl-claude", "claude"),
            template("tpl-opencode", "opencode"),
            template("tpl-codex", "codex"),
            template("tpl-pi", "pi"),
        ]);
    });

    afterEach(() => {
        providerMock.plainIds = [];
    });

    it("lists Pi and OpenCode with the others, A to Z for a new person, with no Preview group, header or toggle", async () => {
        render(() => <AgentPicker model={makeMockModel() as any} />);
        await screen.findByTestId("agent-card-tpl-pi");
        expect(cardsInList()).toEqual(["tpl-claude", "tpl-codex", "tpl-opencode", "tpl-pi"]);
        expect(screen.queryByTestId("agent-preview-section")).toBeNull();
        expect(screen.queryByTestId("agent-preview-toggle")).toBeNull();
        expect(screen.queryByText(/Preview agent CLIs/)).toBeNull();
    });

    it("makes only the first card the default choice", async () => {
        render(() => <AgentPicker model={makeMockModel() as any} />);
        await screen.findByTestId("agent-card-tpl-pi");
        expect(screen.getByTestId("agent-card-tpl-claude")).toHaveAttribute("data-default-focus", "true");
        expect(screen.getByTestId("agent-card-tpl-opencode")).toHaveAttribute("data-default-focus", "false");
        expect(screen.getByTestId("agent-card-tpl-pi")).toHaveAttribute("data-default-focus", "false");
    });

    it("keeps a chip filter's matches in the same list", async () => {
        vi.mocked(RpcApi.InstallCheckCommand).mockImplementation(
            async (_client: unknown, req: { providerId: string }) => ({ installed: req.providerId === "opencode", version: null }) as any
        );
        render(() => <AgentPicker model={makeMockModel() as any} />);
        const installed = await screen.findByRole("button", { name: /Installed/ });
        await waitFor(() => expect(installed).not.toBeDisabled());
        fireEvent.click(installed);
        await waitFor(() => expect(cardsInList()).toEqual(["tpl-opencode"]));
        expect(screen.queryByTestId("agent-preview-toggle")).toBeNull();
    });
});

describe("AgentPicker — install check on mount", () => {
    it("checks each agent once and each provider CLI once, whatever order the answers arrive in", async () => {
        const agents = Array.from({ length: 40 }, (_, i) =>
            baseDef({ id: `tpl-${i}`, slug: `t${i}`, name: `T${i}`, is_seeded: 1, provider: "", memory_id: `mem-${i}` })
        );
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue(agents);
        // Every agent's bundle resolves to the npm-installable provider, one
        // answer at a time, so the effect sees 40 separate state changes.
        const pendingBundles: (() => void)[] = [];
        vi.mocked(RpcApi.GetBundleCommand).mockImplementation(
            () =>
                new Promise((resolve) =>
                    pendingBundles.push(() =>
                        resolve({ provider: "codex" } as Awaited<ReturnType<typeof RpcApi.GetBundleCommand>>)
                    )
                )
        );
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: true, version: null, path: null, source: null });

        render(() => <AgentPicker model={makeMockModel() as unknown as AgentViewModel} />);
        await screen.findByTestId("agent-card-tpl-39");
        await waitFor(() => expect(pendingBundles.length).toBeGreaterThan(0));
        while (pendingBundles.length > 0) {
            pendingBundles.shift()!();
            await new Promise((r) => setTimeout(r, 0));
        }

        expect(RpcApi.GetBundleCommand).toHaveBeenCalledTimes(40);
        expect(RpcApi.InstallCheckCommand).toHaveBeenCalledTimes(1);
    });
});

// SPEC_AGENT_PICKER_INLINE_CREATE_2026_10_18.md §1: a CLI AgentMux doesn't
// install (no npm package; "claude" in this file's provider mock) is checked
// like any other, so its card shows the ribbon exactly when the Toolchain
// pane, which reads the same check, says "not found".
describe("AgentPicker — a CLI AgentMux doesn't install", () => {
    it("is checked, without a package, and the card shows the ribbon when it is missing", async () => {
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: false, version: null, path: null, source: null });
        render(() => <AgentPicker model={makeMockModel() as unknown as AgentViewModel} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        await waitFor(() => expect(card.dataset.installed).toBe("false"));
        expect(vi.mocked(RpcApi.InstallCheckCommand).mock.calls[0][1]).toEqual({
            providerId: "claude",
            cliCommand: "claude",
            npmPackage: undefined,
        });
    });

    it("shows no ribbon when the user's own copy is found", async () => {
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({
            installed: true,
            version: "1.0.0",
            path: "/home/u/.local/bin/claude",
            source: "system_path",
        });
        render(() => <AgentPicker model={makeMockModel() as unknown as AgentViewModel} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        await waitFor(() => expect(card.dataset.installed).toBe("true"));
    });

    it("asks again when another view forgets the answer, so a stale ribbon goes", async () => {
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: false, version: null, path: null, source: null });
        render(() => <AgentPicker model={makeMockModel() as unknown as AgentViewModel} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        await waitFor(() => expect(card.dataset.installed).toBe("false"));
        // The Toolchain pane's refresh (or another picker's install) found it.
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({
            installed: true,
            version: "1.0.0",
            path: "/home/u/.local/bin/claude",
            source: "system_path",
        });
        invalidateInstallCheck("claude");
        await waitFor(() => expect(card.dataset.installed).toBe("true"));
    });

    it("opens its panel telling it the CLI wasn't found, and no modal", async () => {
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: false, version: null, path: null, source: null });
        render(() => <AgentPicker model={makeMockModel() as unknown as AgentViewModel} />);
        const card = await screen.findByTestId("agent-card-tpl-claude");
        await waitFor(() => expect(card.dataset.installed).toBe("false"));
        fireEvent.click(card);
        expect((await screen.findByTestId("create-panel-stub")).dataset.installed).toBe("false");
        expect(modalLayerOpen).not.toHaveBeenCalled();
    });
});

// SPEC_AGENT_PICKER_FILTER_SEARCH_2026_08_17.md
describe("AgentPicker — filter bar", () => {
    it("renders the filter bar above MyAgentsList", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const bar = await screen.findByTestId("agent-picker-filter-bar");
        const myAgents = await screen.findByTestId("my-agents-list-mock");
        expect(bar.compareDocumentPosition(myAgents) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("threads typed text into MyAgentsList's nameFilter prop", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const input = await screen.findByTestId("agent-picker-filter-input");
        fireEvent.input(input, { target: { value: "mak" } });
        const myAgents = await screen.findByTestId("my-agents-list-mock");
        await waitFor(() => expect(myAgents.getAttribute("data-name-filter")).toBe("mak"));
    });

    it("clear button resets the query and hides itself", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const input = await screen.findByTestId("agent-picker-filter-input");
        fireEvent.input(input, { target: { value: "mak" } });
        const clearBtn = await screen.findByTestId("agent-picker-filter-clear");
        fireEvent.click(clearBtn);

        const myAgents = await screen.findByTestId("my-agents-list-mock");
        await waitFor(() => expect(myAgents.getAttribute("data-name-filter")).toBe(""));
        expect(screen.queryByTestId("agent-picker-filter-clear")).toBeNull();
    });

    it("does not narrow the template card grid — My Agents only (Q1)", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const input = await screen.findByTestId("agent-picker-filter-input");
        fireEvent.input(input, { target: { value: "zzz-matches-nothing" } });
        // The template card is unrelated to the query and must still render
        // — the filter is scoped to MyAgentsList only, per the spec's Q1
        // recommendation (confirmed by the human operator).
        await waitFor(() => {
            expect(screen.queryByTestId("agent-card-tpl-claude")).not.toBeNull();
        });
    });

    it("does not autofocus the filter input on mount (Q2)", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const input = await screen.findByTestId("agent-picker-filter-input");
        expect(document.activeElement).not.toBe(input);
    });

    it("keeps the filter's accessible name when the short placeholder is shown", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        const input = await screen.findByTestId("agent-picker-filter-input");
        expect(input.getAttribute("placeholder")).toBe("Filter");
        expect(input.getAttribute("aria-label")).toBe("Filter agents");
    });
});

describe("AgentPicker — agents:changed refetch", () => {
    // REPORT_AGENT_PANE_SIDE_BY_SIDE_SCROLL_AND_FOCUS_QUIRKS_2026_09_23.md §2:
    // every refetch used to hand <For> brand-new objects, remounting every
    // card and re-running the default card's focus() — the "pane scrolls to
    // New Agent for no reason" report.
    const pickerModel = () => makeMockModel() as unknown as AgentViewModel;
    const fireAgentsChanged = async () => {
        const { muxEventSubscribe } = await import("@/app/store/mps");
        for (const [sub] of vi.mocked(muxEventSubscribe).mock.calls) {
            if (sub.eventType === "agents:changed") sub.handler(undefined as never);
        }
    };

    it("keeps unchanged cards mounted across a refetch", async () => {
        render(() => <AgentPicker model={pickerModel()} />);
        await screen.findByTestId("agent-card-tpl-claude");
        expect(cardMountSpy).toHaveBeenCalledTimes(1);

        // Same content, fresh objects — exactly what a real RPC round-trip returns.
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([{ ...claudeTemplate }, { ...userAgent }]);
        await fireAgentsChanged();
        await waitFor(() => expect(RpcApi.ListAgentDefinitionsCommand).toHaveBeenCalledTimes(2));
        await new Promise((r) => setTimeout(r, 0));

        expect(cardMountSpy).toHaveBeenCalledTimes(1);
    });

    it("still re-renders a card whose definition actually changed", async () => {
        render(() => <AgentPicker model={pickerModel()} />);
        await screen.findByTestId("agent-card-tpl-claude");

        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([
            { ...claudeTemplate, name: "Claude Code 2" },
            { ...userAgent },
        ]);
        await fireAgentsChanged();

        expect(await screen.findByText("Claude Code 2")).toBeTruthy();
    });

    it("passes its own blockId to the cards so default focus is pane-scoped", async () => {
        render(() => <AgentPicker model={pickerModel()} />);
        await screen.findByTestId("agent-card-tpl-claude");
        expect(screen.getByTestId("agent-card-tpl-claude").getAttribute("data-block-id")).toBe("blk-1");
    });
});

describe("AgentPicker — a pane that srv held an open for", () => {
    const hosty = baseDef({ id: "user-hosty", slug: "hosty", name: "Hosty", is_seeded: 0, working_directory: "/w/shared/work" });
    const pair = { host_id: "user-hosty", host_name: "Hosty", container_id: "user-aria", container_name: "Aria" };
    const askingModel = () => ({ ...makeMockModel(), blockAtom: () => ({ meta: { "layout:agent": "user-hosty" } }) });

    beforeEach(() => {
        vi.mocked(RpcApi.ListAgentDefinitionsCommand).mockResolvedValue([claudeTemplate, hosty]);
        vi.mocked(RpcApi.FolderOverlapCheckCommand).mockResolvedValue({ overlaps: [pair] } as any);
    });

    it("asks the person in place, naming both agents", async () => {
        render(() => <AgentPicker model={askingModel() as any} />);
        const panel = await screen.findByTestId("shared-folder-panel");
        expect(panel.textContent).toContain("Hosty");
        expect(panel.textContent).toContain("Aria");
        expect(RpcApi.FolderOverlapCheckCommand).toHaveBeenCalledWith(expect.anything(), { agent_id: "user-hosty", folder: "/w/shared/work" });
    });

    it("opens the agent into this pane once the person has gone ahead, and launches nothing else", async () => {
        const model = askingModel();
        vi.mocked(RpcApi.AgentOpenCommand).mockResolvedValue({ block_id: "blk-1" } as any);
        render(() => <AgentPicker model={model as any} />);
        fireEvent.click(await screen.findByTestId("shared-folder-go-ahead"));
        await waitFor(() =>
            expect(RpcApi.AgentOpenCommand).toHaveBeenCalledWith(expect.anything(), { agent_id: "user-hosty", into_block_id: "blk-1", focus: true })
        );
        expect(RpcApi.FolderOverlapAcceptCommand).toHaveBeenCalledWith(expect.anything(), { host_id: "user-hosty", container_id: "user-aria" });
        expect(model.launchAgentDefinition).not.toHaveBeenCalled();
    });

    it("is an ordinary picker again when the person does not open it", async () => {
        render(() => <AgentPicker model={askingModel() as any} />);
        fireEvent.click(await screen.findByTestId("shared-folder-cancel"));
        await waitFor(() => expect(screen.queryByTestId("shared-folder-panel")).toBeNull());
        expect(RpcApi.SetMetaCommand).toHaveBeenCalledWith(expect.anything(), { oref: "block:blk-1", meta: { "layout:agent": null } });
        expect(RpcApi.AgentOpenCommand).not.toHaveBeenCalled();
    });

    it("asks nothing when the agent shares no folder, so the open that srv is making goes on", async () => {
        vi.mocked(RpcApi.FolderOverlapCheckCommand).mockResolvedValue({ overlaps: [] } as any);
        render(() => <AgentPicker model={askingModel() as any} />);
        await waitFor(() => expect(RpcApi.FolderOverlapCheckCommand).toHaveBeenCalled());
        expect(screen.queryByTestId("shared-folder-panel")).toBeNull();
    });
});

describe("AgentPicker — On this computer (Omarchy)", () => {
    const omarchyAgent = (id: string, over: Record<string, unknown> = {}) => ({
        id,
        providerId: id,
        isDefault: false,
        signedIn: false,
        tierLabel: null,
        runsFromPath: true,
        ...over,
    });
    const detect = (agents: Array<Record<string, unknown>>, defaultAgent: string | null = null, version: string | null = null) =>
        vi.mocked(RpcApi.OmarchyDetectCommand).mockResolvedValue({ present: true, agents, defaultAgent, version } as any);
    const group = () => screen.getByTestId("agent-omarchy-list");
    const theirs = () => group().querySelector("[data-testid='agent-card-tpl-claude']")!;
    const ours = () => screen.getByTestId("agent-templates-list").querySelector("[data-testid='agent-card-tpl-claude']")!;

    it("shows no group anywhere but Omarchy, and labels no card", async () => {
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-card-tpl-claude")).not.toBeNull());
        expect(RpcApi.OmarchyDetectCommand).toHaveBeenCalled();
        expect(screen.queryByTestId("agent-omarchy-header")).toBeNull();
        expect(screen.getByTestId("agent-card-tpl-claude").getAttribute("data-title-suffix")).toBe("");
    });

    it("shows the group, the Omarchy card labelled (Omarchy) and AgentMux's own card of the same harness labelled (AgentMux)", async () => {
        detect([omarchyAgent("claude", { isDefault: true, signedIn: true, tierLabel: "Max" })]);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        expect(theirs().getAttribute("data-title-suffix")).toBe("(Omarchy)");
        expect(theirs().getAttribute("data-extra-tags")).toBe("omarchy-default,omarchy-signed-in");
        expect(ours().getAttribute("data-title-suffix")).toBe("(AgentMux)");
    });

    it("gives the keyboard to the person's Omarchy default, not to the first New Agent card", async () => {
        detect([omarchyAgent("claude", { isDefault: true })], "claude");
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        expect(theirs().getAttribute("data-default-focus")).toBe("true");
        expect(screen.queryByTestId("agent-omarchy-default-note")).toBeNull();
    });

    it("says how to choose a default when there is none, and names one AgentMux can't run", async () => {
        detect([omarchyAgent("claude")], null);
        const model = makeMockModel();
        const first = render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-default-note")).not.toBeNull());
        expect(theirs().getAttribute("data-default-focus")).toBe("false");
        expect(screen.getByTestId("agent-omarchy-default-note").textContent).toContain("omarchy default agent");
        first.unmount();
        detect([omarchyAgent("claude")], "amp");
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-default-note")).not.toBeNull());
        expect(screen.getByTestId("agent-omarchy-default-note").textContent).toContain("amp");
    });

    it("names Omarchy's version in the group's heading when it is known", async () => {
        detect([omarchyAgent("claude")], null, "4.6.0");
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        expect(screen.getByTestId("agent-omarchy-header").textContent).toContain("4.6.0");
    });

    it("lists only the agents Omarchy has that the picker has a harness for", async () => {
        detect([omarchyAgent("claude"), omarchyAgent("codex")]);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        const ids = [...group().querySelectorAll("[data-testid^='agent-card-']")].map((el) => el.getAttribute("data-testid"));
        expect(ids).toEqual(["agent-card-tpl-claude"]);
    });

    it("opens the new-agent panel for the Omarchy card as an agent that runs the copy on this computer", async () => {
        detect([omarchyAgent("claude")]);
        vi.mocked(RpcApi.InstallCheckCommand).mockResolvedValue({ installed: false, version: null } as any);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        fireEvent.click(theirs());
        await waitFor(() => expect(screen.queryByTestId("create-panel-stub")).not.toBeNull());
        // The copy is on PATH: no install step, whatever AgentMux's own copy's check says.
        expect(screen.getByTestId("create-panel-stub").getAttribute("data-cli-source")).toBe("system");
        expect(screen.getByTestId("create-panel-stub").getAttribute("data-installed")).toBe("true");
        expect(theirs().getAttribute("data-expanded")).toBe("true");
        // The same harness's own card is not the one that opened.
        expect(ours().getAttribute("data-expanded")).toBe("false");
    });

    it("opens AgentMux's own card as an agent that runs AgentMux's copy, Omarchy or not", async () => {
        detect([omarchyAgent("claude")]);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        fireEvent.click(ours());
        await waitFor(() => expect(screen.queryByTestId("create-panel-stub")).not.toBeNull());
        expect(screen.getByTestId("create-panel-stub").getAttribute("data-cli-source")).toBe("");
        expect(ours().getAttribute("data-expanded")).toBe("true");
        expect(theirs().getAttribute("data-expanded")).toBe("false");
    });

    it("keeps a separate draft for the Omarchy card, so a runtime picked in AgentMux's own panel is not carried over", async () => {
        detect([omarchyAgent("claude")]);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        fireEvent.click(ours());
        await waitFor(() => expect(panelProps.current?.cliSource).toBeUndefined());
        const ownDraft = panelProps.current.draft;
        fireEvent.click(theirs());
        await waitFor(() => expect(panelProps.current?.cliSource).toBe("system"));
        expect(panelProps.current.draft).not.toBe(ownDraft);
        // Back to AgentMux's own card: its draft is the one it had.
        fireEvent.click(ours());
        await waitFor(() => expect(panelProps.current?.cliSource).toBeUndefined());
        expect(panelProps.current.draft).toBe(ownDraft);
    });

    it("cannot start an Omarchy agent whose command AgentMux runs is not on PATH, and says why", async () => {
        detect([omarchyAgent("claude", { runsFromPath: false })]);
        const model = makeMockModel();
        render(() => <AgentPicker model={model as any} />);
        await waitFor(() => expect(screen.queryByTestId("agent-omarchy-header")).not.toBeNull());
        expect(theirs().getAttribute("data-disabled")).toBe("true");
        expect(theirs().getAttribute("data-unavailable")).toContain("isn't on PATH");
    });
});
