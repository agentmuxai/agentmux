// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Invented ids and story data. Nothing here is a real host, person, project, or fleet name. */
export const DEMO = {
    client: "demo-client",
    window: "demo-window",
    workspace: "demo-ws",
    tab: "demo-tab",
    layout: "demo-layout",
    swarm: "block-swarm",
    kanban: "block-kanban",
    board: "demo-board",
    boardSlug: "pocket-orchard",
    agentBlock: "demo-agent-marlowe",
    editorFile: "/pocket-orchard/brief.md",
} as const;

type Obj = Record<string, unknown>;

function row(otype: string, oid: string, extra: Obj): Obj {
    return { otype, oid, version: 1, meta: {}, ...extra };
}

function leaf(id: string, blockId: string): Obj {
    // A child of a row is a column, the same way a stored layout tree is.
    return { id, flexDirection: "column", size: 1, data: { blockId } };
}

/** The five invented agents of the Pocket Orchard team. Their state feeds Swarm and the Kanban. */
export const AGENTS = [
    {
        slug: "marlowe",
        name: "Marlowe",
        blockId: "demo-agent-marlowe",
        color: "#7c9ee8", // colour: fixed
        provider: "claude",
        state: "working",
        line: "Planning the Pocket Orchard beta checklist",
    },
    {
        slug: "juniper",
        name: "Juniper",
        blockId: "demo-agent-juniper",
        color: "#d89161", // colour: fixed
        provider: "claude",
        state: "working",
        line: "Sketching the seed packet illustrations",
    },
    {
        slug: "tobin",
        name: "Tobin",
        blockId: "demo-agent-tobin",
        color: "#67b58c", // colour: fixed
        provider: "codex",
        state: "working",
        line: "Wiring the planting calendar reminders",
    },
    {
        slug: "saffron",
        name: "Saffron",
        blockId: "demo-agent-saffron",
        color: "#c68bd4", // colour: fixed
        provider: "claude",
        state: "idle",
        line: "Reviewing the garden sharing pull request",
    },
    {
        slug: "oleander",
        name: "Oleander",
        blockId: "demo-agent-oleander",
        color: "#d6c168", // colour: fixed
        provider: "gemini",
        state: "working",
        line: "Testing the frost alert wording",
    },
] as const;

export const AGENT_BLOCK_IDS: string[] = AGENTS.map((agent) => agent.blockId);

function agentMeta(agent: (typeof AGENTS)[number]): Obj {
    return {
        view: "agent",
        controller: "cmd",
        agentId: agent.slug,
        agentName: agent.name,
        agentProvider: agent.provider,
        agentOutputFormat: "claude-stream-json",
        agentIcon: agent.provider === "gemini" ? "gemini" : agent.provider === "codex" ? "openai" : "claude",
        agentColor: agent.color,
        "term:live_phrase": agent.line,
        "term:live_phrase_src": "agent",
    };
}

/** The objects a window needs before any view can mount: client, window, workspace, tab, layout, Swarm, Kanban. */
export function seedObjects(): Map<string, Obj> {
    const layout = row("layout", DEMO.layout, {
        focusednodeid: "demo-n-welcome",
        rootnode: {
            id: "demo-root",
            flexDirection: "row",
            size: 1,
            children: [leaf("demo-n-welcome", "demo-welcome")],
        },
    });
    const objects: Obj[] = [
        row("client", DEMO.client, { windowids: [DEMO.window] }),
        row("window", DEMO.window, {
            workspaceid: DEMO.workspace,
            pos: { x: 0, y: 0 },
            winsize: { width: 1200, height: 800 },
            lastfocusts: 0,
        }),
        row("workspace", DEMO.workspace, {
            name: "Pocket Orchard",
            tabids: [DEMO.tab],
            pinnedtabids: [],
            activetabid: DEMO.tab,
        }),
        row("tab", DEMO.tab, {
            name: "Pocket Orchard",
            layoutstate: DEMO.layout,
            blockids: ["demo-welcome"],
        }),
        layout,
        row("block", "demo-welcome", {
            parentoref: `tab:${DEMO.tab}`,
            meta: { view: "help", "help:title": "Pocket Orchard demo" },
        }),
        ...AGENTS.map((agent) => row("block", agent.blockId, { parentoref: `tab:${DEMO.tab}`, meta: agentMeta(agent) })),
    ];
    return new Map(objects.map((obj) => [`${obj.otype}:${obj.oid}`, obj]));
}

/** A created agent pane is seeded as Marlowe so the tour shows a real conversation, not a blank picker. */
export function seededCreatedBlock(def: unknown): { oid: string; meta: Obj } | null {
    const meta = (def as { meta?: Obj } | null)?.meta ?? {};
    if (meta.view !== "agent") return null;
    const agent = AGENTS[0];
    return { oid: agent.blockId, meta: { ...meta, ...agentMeta(agent) } };
}

function isoAt(now: number, minutesAgo: number): string {
    return new Date(now - minutesAgo * 60_000).toISOString();
}

/** One agent pane's transcript: a short invented Pocket Orchard planning exchange, as stream-json NDJSON lines. */
export function seedAgentLines(now = Date.now()): string[] {
    const raws: Obj[] = [
        {
            type: "user",
            message: { role: "user", content: "Turn the Pocket Orchard beta checklist into this week's build plan." },
            timestamp: isoAt(now, 42),
        },
        {
            type: "text",
            content:
                "I split the beta checklist into three slices for Pocket Orchard: the planting calendar, seed catalog import, and garden sharing. The calendar is the first slice.\n\nI also have one question for you: should frost alerts use the nearest town or the garden's saved postcode?",
        },
        { type: "tool_call", tool: "Write", id: "demo-tool-plan", params: { file_path: "/pocket-orchard/plan.md" } },
        { type: "tool_result", tool: "Write", id: "demo-tool-plan", status: "success", duration: 0.2 },
        {
            type: "text",
            content:
                "The plan is saved in `/pocket-orchard/plan.md`. I drafted four cards for this week and left the frost-alert decision open for you to choose.",
        },
    ];
    return raws.map((raw) => JSON.stringify(raw));
}

/** The invented file the read-only Editor opens during the tour. */
export function seedEditorFile(): { path: string; content: string } {
    return {
        path: DEMO.editorFile,
        content: [
            "# Pocket Orchard beta brief",
            "",
            "Pocket Orchard is a small garden-planning project with one calm promise:",
            "tell a person what to plant this week and when to water it.",
            "",
            "## Beta slice",
            "- Planting calendar with weekly reminders",
            "- Seed catalog import from a saved list",
            "- Share one garden bed with a helper",
            "",
            "## Open question",
            "Frost alerts: nearest town or the garden's saved postcode?",
            "",
        ].join("\n"),
    };
}

function kanbanAgent(slug: string, state: string): Obj {
    const agent = AGENTS.find((a) => a.slug === slug)!;
    return {
        name: agent.slug,
        display: agent.name,
        uid: `demo-uid-${agent.slug}`,
        block_id: agent.blockId,
        state,
        color: agent.color,
    };
}

/** The seeded Pocket Orchard Kanban: eight cards across the default columns, one waiting on the person. */
function kanbanCardBase(now: number, num: number, repo: string): Obj {
    return {
        num,
        board_id: DEMO.board,
        board: DEMO.boardSlug,
        task_ref: `orchard#${num}`,
        repo,
        branch: "",
        pr_url: "",
        rank: num,
        review_required: true,
        checklist: [],
        question: "",
        note: "",
        requested_by: "person",
        requested_by_kind: "person",
        request_text: "",
        filed_by: "operator",
        updated_at: now - num * 60_000,
    };
}

function kanbanTask(
    now: number,
    agentOf: (slug: string) => Obj,
    id: string,
    num: number,
    title: string,
    kind: string,
    state: string,
    target: string | null,
    claimed: string | null,
    card: Obj = {},
    extra: Obj = {}
): Obj {
    const targetAgent = target ? agentOf(target) : null;
    const holder = claimed ? agentOf(claimed) : null;
    return {
        id,
        v: `v${num}`,
        title,
        payload: `Work for the Pocket Orchard beta: ${title}`,
        kind,
        target_agent: targetAgent?.name ?? "",
        target_agent_uid: (targetAgent?.uid as string) ?? "",
        target_agent_name: (targetAgent?.display as string) ?? "",
        priority: 0,
        state,
        claimed_by: holder?.name ?? "",
        claimed_by_uid: (holder?.uid as string) ?? "",
        claimed_by_name: (holder?.display as string) ?? null,
        claim_expires: null,
        attempts: state === "open" ? 0 : 1,
        max_attempts: 3,
        created_by: "operator",
        created_at: now - (40 - num) * 60_000,
        updated_at: now - num * 60_000,
        result: state === "done" ? "Merged and checked on the demo board." : "",
        card: {
            ...kanbanCardBase(now, num, "pocket-orchard/app"),
            ...(claimed ? { branch: `team/card-${num}` } : {}),
            ...card,
            updated_at: now - num * 60_000,
        },
        holder,
        holder_unavailable: null,
        accepted_by: null,
        ...extra,
    };
}

function seedTaskListEarly(now: number, agentOf: (slug: string) => Obj): Obj[] {
    const task = (id: string, num: number, title: string, kind: string, state: string, target: string | null, claimed: string | null, card: Obj = {}, extra: Obj = {}): Obj =>
        kanbanTask(now, agentOf, id, num, title, kind, state, target, claimed, card, extra);
    return [
        task("demo-task-1", 1, "Spec: Pocket Orchard planting calendar", "spec", "open", "marlowe", null, { requested_by_kind: "operator", request_text: "Plan the first beta slice." }),
        task("demo-task-2", 2, "Build: Seed catalog import", "build", "open", "tobin", null),
        task("demo-task-3", 3, "Research: Drought-tolerant herbs", "research", "claimed", "saffron", "saffron", {
            branch: "team/herbs-research",
        }),
        task("demo-task-4", 4, "Build: Planting reminder cards", "build", "claimed", "tobin", "tobin", {
            branch: "team/reminders",
            pr_url: "https://demo.example/pocket-orchard/app/pull/18",
            pr: { merged_at: null, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-18",
                    url: "https://demo.example/pocket-orchard/app/pull/18",
                    title: "Planting reminder cards",
                    state: "open",
                    draft: false,
                    author: "tobin",
                    reviewers: [],
                    review_decision: "review_required",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "reviewer",
                    updated_at: now - 120_000,
                },
            ],
        }),
    ];
}

function seedTaskListLate(now: number, agentOf: (slug: string) => Obj): Obj[] {
    const task = (id: string, num: number, title: string, kind: string, state: string, target: string | null, claimed: string | null, card: Obj = {}, extra: Obj = {}): Obj =>
        kanbanTask(now, agentOf, id, num, title, kind, state, target, claimed, card, extra);
    return [
        task(
            "demo-task-5",
            5,
            "Build: Frost warning alerts",
            "build",
            "blocked",
            "juniper",
            "juniper",
            {
                branch: "team/frost-alerts",
                question: "Should frost alerts use the nearest town or the garden's saved postcode?",
                note: "Waiting for the person's choice before wiring the alert location.",
            },
            { question: "Should frost alerts use the nearest town or the garden's saved postcode?" }
        ),
        task("demo-task-6", 6, "Build: Share a garden bed", "build", "claimed", "oleander", "oleander", {
            branch: "team/garden-sharing",
            pr_url: "https://demo.example/pocket-orchard/app/pull/21",
            pr: { merged_at: null, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-21",
                    url: "https://demo.example/pocket-orchard/app/pull/21",
                    title: "Share a garden bed",
                    state: "open",
                    draft: false,
                    author: "oleander",
                    reviewers: [{ kind: "agent", name: "Saffron", state: "approved", at: now - 300_000 }],
                    review_decision: "approved",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "queue",
                    updated_at: now - 180_000,
                },
            ],
        }),
        task("demo-task-7", 7, "Build: Watering schedule view", "build", "done", "tobin", "tobin", {
            branch: "team/watering",
            pr_url: "https://demo.example/pocket-orchard/app/pull/12",
            pr: { merged_at: now - 2 * 24 * 60 * 60_000, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-12",
                    url: "https://demo.example/pocket-orchard/app/pull/12",
                    title: "Watering schedule view",
                    state: "merged",
                    draft: false,
                    author: "tobin",
                    reviewers: [{ kind: "agent", name: "Saffron", state: "approved", at: now - 2 * 24 * 60 * 60_000 }],
                    review_decision: "approved",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "none",
                    updated_at: now - 2 * 24 * 60 * 60_000,
                },
            ],
        }),
        task("demo-task-8", 8, "Build: Onboarding checklist", "build", "done", "marlowe", "marlowe", {
            branch: "team/onboarding",
            pr_url: "https://demo.example/pocket-orchard/app/pull/7",
            pr: { merged_at: now - 8 * 24 * 60 * 60_000, released_in: "1.4.0", released_at: now - 6 * 24 * 60 * 60_000 },
            prs: [
                {
                    id: "pr-7",
                    url: "https://demo.example/pocket-orchard/app/pull/7",
                    title: "Onboarding checklist",
                    state: "merged",
                    draft: false,
                    author: "marlowe",
                    reviewers: [{ kind: "agent", name: "Saffron", state: "approved", at: now - 8 * 24 * 60 * 60_000 }],
                    review_decision: "approved",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "none",
                    updated_at: now - 8 * 24 * 60 * 60_000,
                },
            ],
        }),
    ];
}

export function seedKanban(now = Date.now()): Obj {
    const agents = AGENTS.map((a) => kanbanAgent(a.slug, a.state));
    const agentOf = (slug: string) => agents.find((a) => a.name === slug)!;
    const tasks = [...seedTaskListEarly(now, agentOf), ...seedTaskListLate(now, agentOf)];
    const boardInfo = {
        id: DEMO.board,
        slug: DEMO.boardSlug,
        name: "Pocket Orchard",
        tier: "local",
        readable: true,
        agents: [],
        default: true,
        archived: false,
        open: tasks.filter((t) => t.state !== "done" && t.state !== "cancelled" && t.state !== "failed").length,
        total: tasks.length,
        stages_default: true,
        stages_rev: 1,
        stages: null,
    };
    return {
        tasks,
        agents,
        boards: [boardInfo],
        board: DEMO.boardSlug,
        default_board: DEMO.boardSlug,
        agent_colors: Object.fromEntries(AGENTS.map((a) => [`demo-uid-${a.slug}`, a.color])),
        stamp: now,
        now,
        task_total: tasks.length,
        task_limit: 100,
        names: Object.fromEntries(AGENTS.map((a) => [`demo-uid-${a.slug}`, a.name])),
    };
}

/** Widget entries so Memory and Editor, which have no palette command, can be clicked. */
export function spikeWidgets(): Record<string, Obj> {
    const entry = (view: string, label: string, order: number, meta: Obj = {}): Obj => ({
        label,
        "display:pinned": true,
        "display:order": order,
        blockdef: { meta: { view, ...meta } },
    });
    return {
        "defwidget@memory": entry("memory", "Memory", 1),
        "defwidget@editor": entry("editor", "Editor", 2, { file: DEMO.editorFile }),
    };
}

/** Stage counts for the seeded board, so the stage/count reads also carry data. */
export function seedStageCounts(now = Date.now()): Obj {
    const board = seedKanban(now) as { tasks: Array<{ state: string; kind: string; card: Obj }>; board: string };
    const sources = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];
    const count = (source: string) => {
        if (source === "backlog") return board.tasks.filter((t) => t.state === "open" || t.state === "held").length;
        if (source === "progress") return board.tasks.filter((t) => t.state === "claimed" && t.kind === "build" && !t.card.pr_url).length;
        if (source === "research") return board.tasks.filter((t) => t.state === "claimed" && t.kind === "research").length;
        if (source === "needs") return board.tasks.filter((t) => t.state === "blocked" || t.state === "failed").length;
        if (source === "review") return board.tasks.filter((t) => t.state === "claimed" && t.card.pr_url).length;
        if (source === "merged") return board.tasks.filter((t) => t.state === "done" && t.card.pr && !(t.card.pr as Obj).released_in).length;
        if (source === "released") return board.tasks.filter((t) => t.state === "done" && t.card.pr && (t.card.pr as Obj).released_in).length;
        return 0;
    };
    return {
        board: board.board,
        now,
        stages: sources.map((source) => ({
            source,
            count: count(source),
            held: 0,
            oldest_updated_at: null,
            median_tokens: null,
        })),
    };
}
