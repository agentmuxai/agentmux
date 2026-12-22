// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Invented ids and story data for the acme-web landing story. Nothing here is a real host, person, project, or fleet name. */
export const DEMO = {
    client: "demo-client",
    window: "demo-window",
    workspace: "demo-ws",
    tab: "demo-tab",
    layout: "demo-layout",
    swarm: "block-swarm",
    kanban: "block-kanban",
    board: "demo-board",
    boardSlug: "acme-web",
    agentBlock: "demo-agent-endpoint-tests",
    editorFile: "/acme-web/src/components/Header.tsx",
    product: "acme-web",
    boardName: "Acme Web",
} as const;

type Obj = Record<string, unknown>;

/** Story branches the visitor's own actions can take in the in-memory demo. */
export type DemoStoryState = {
    /** The payment-provider option chosen for the tests agent's question. */
    paymentProvider: string | null;
    /** The one named Kanban card was dragged to its agent. */
    movedCard: boolean;
};

function row(otype: string, oid: string, extra: Obj): Obj {
    return { otype, oid, version: 1, meta: {}, ...extra };
}

function leaf(id: string, blockId: string): Obj {
    // A child of a row is a column, the same way a stored layout tree is.
    return { id, flexDirection: "column", size: 1, data: { blockId } };
}

/** The five invented role agents of the acme-web story; names match the landing scenes. */
export const AGENTS = [
    {
        slug: "web-frontend",
        name: "web-frontend",
        blockId: "demo-agent-web-frontend",
        color: "#7c9ee8", // colour: fixed
        provider: "claude",
        state: "working",
        line: "Editing Header.tsx to show the cart total",
    },
    {
        slug: "totals-service",
        name: "totals-service",
        blockId: "demo-agent-totals-service",
        color: "#d89161", // colour: fixed
        provider: "codex",
        state: "working",
        line: "Adding GET /cart/total with tax",
    },
    {
        slug: "endpoint-tests",
        name: "endpoint-tests",
        blockId: "demo-agent-endpoint-tests",
        color: "#67b58c", // colour: fixed
        provider: "claude",
        state: "working",
        line: "Writing cart total tests and waiting on the payment stub choice",
    },
    {
        slug: "readme-writer",
        name: "readme-writer",
        blockId: "demo-agent-readme-writer",
        color: "#c68bd4", // colour: fixed
        provider: "claude",
        state: "idle",
        line: "Updating README with the cart total endpoint",
    },
    {
        slug: "delivery-lead",
        name: "delivery-lead",
        blockId: "demo-agent-delivery-lead",
        color: "#d6c168", // colour: fixed
        provider: "gemini",
        state: "working",
        line: "Writing the cart total build card",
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
            name: DEMO.boardName,
            tabids: [DEMO.tab],
            pinnedtabids: [],
            activetabid: DEMO.tab,
        }),
        row("tab", DEMO.tab, {
            name: DEMO.boardName,
            layoutstate: DEMO.layout,
            blockids: ["demo-welcome"],
        }),
        layout,
        row("block", "demo-welcome", {
            parentoref: `tab:${DEMO.tab}`,
            meta: { view: "help", "help:title": `${DEMO.boardName} demo` },
        }),
        ...AGENTS.map((agent) => row("block", agent.blockId, { parentoref: `tab:${DEMO.tab}`, meta: agentMeta(agent) })),
    ];
    return new Map(objects.map((obj) => [`${obj.otype}:${obj.oid}`, obj]));
}

/** A created agent pane is seeded as the tests agent so the tour shows the story's question, not a blank picker. */
export function seededCreatedBlock(def: unknown): { oid: string; meta: Obj } | null {
    const meta = (def as { meta?: Obj } | null)?.meta ?? {};
    if (meta.view !== "agent") return null;
    const agent = AGENTS.find((a) => a.slug === "endpoint-tests") ?? AGENTS[0];
    return { oid: agent.blockId, meta: { ...meta, ...agentMeta(agent) } };
}

function isoAt(now: number, minutesAgo: number): string {
    return new Date(now - minutesAgo * 60_000).toISOString();
}

/** One agent pane's transcript: the tests agent's early cart-total test and its pending three-option question. */
export function seedAgentLines(now = Date.now(), story?: DemoStoryState): string[] {
    const raws: Obj[] = [
        {
            type: "user",
            message: { role: "user", content: "Can you wire tests for the cart total and the new endpoint?" },
            timestamp: isoAt(now, 42),
        },
        {
            type: "text",
            content:
                "I'll cover the header total and the endpoint total. One choice blocks the stub tests before I continue.",
        },
        {
            type: "tool_call",
            tool: "Write",
            id: "demo-tool-tests",
            params: { file_path: "/acme-web/tests/cart.test.ts" },
        },
        { type: "tool_result", tool: "Write", id: "demo-tool-tests", status: "success", duration: 0.2 },
        {
            type: "text",
            content: "The header test is ready. One decision blocks the stub tests before I can finish.",
        },
        {
            type: "tool_call",
            tool: "AskUserQuestion",
            id: "demo-tool-ask",
            params: {
                questions: [
                    {
                        question: "Which payment provider should the tests stub?",
                        header: "Payment stub",
                        multiSelect: false,
                        options: [
                            { label: "Stripe", description: "Stub the Stripe card flow." },
                            { label: "PayPal", description: "Stub the PayPal redirect flow." },
                            { label: "Manual test double", description: "Use a local fake provider in tests." },
                        ],
                    },
                ],
            },
        },
    ];
    if (story?.paymentProvider) {
        raws.push(
            {
                type: "tool_result",
                tool: "AskUserQuestion",
                id: "demo-tool-ask",
                status: "success",
                duration: 0.4,
                result: story.paymentProvider,
            },
            {
                type: "text",
                content: `Using ${story.paymentProvider} as the test stub. I'll finish the cart total tests and report back on the board.`,
            },
            // The turn ends here; without it a live pane stays on "Working…".
            { type: "result", subtype: "success" }
        );
    }
    return raws.map((raw) => JSON.stringify(raw));
}

/** A neutral transcript for the other seeded role agents; only endpoint-tests carries the pending question. */
export function seedNeutralAgentLines(now = Date.now()): string[] {
    const raws: Obj[] = [
        {
            type: "user",
            message: { role: "user", content: "Can you show the cart total in the header too?" },
            timestamp: isoAt(now, 60),
        },
        { type: "text", content: "I'll keep this lane scoped to the cart-total change and report on the board." },
        { type: "text", content: "The work is in progress; no decision is waiting on the person in this lane." },
    ];
    return raws.map((raw) => JSON.stringify(raw));
}

/** The invented file the read-only Editor opens during the tour. */
export function seedEditorFile(): { path: string; content: string } {
    return {
        path: DEMO.editorFile,
        content: [
            "// acme-web · src/components/Header.tsx",
            "export function Header(props: { items: number; total: number }) {",
            "  return (",
            '    <header class="header">',
            "      Acme",
            '      <span class="cart-total">',
            "        {props.items} items · ${props.total.toFixed(2)}",
            "      </span>",
            "    </header>",
            "  );",
            "}",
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

/** The seeded acme-web Kanban: eight cards across the default columns, one waiting on the person. */
function kanbanCardBase(now: number, num: number, repo: string): Obj {
    return {
        num,
        board_id: DEMO.board,
        board: DEMO.boardSlug,
        task_ref: `${DEMO.product}#${num}`,
        repo,
        branch: "",
        pr_url: "",
        rank: num,
        review_required: true,
        checklist: [],
        after: [],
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
        payload: `Work for the acme-web cart total: ${title}`,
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
            ...kanbanCardBase(now, num, DEMO.product),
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
        task(
            "demo-task-1",
            1,
            "Spec: Cart total in the header",
            "spec",
            "open",
            "delivery-lead",
            null,
            {
                requested_by_kind: "person",
                request_text: "Can you show the cart total in the header too?",
            }
        ),
        task("demo-task-2", 2, "Build: Cart total in the header", "build", "open", "web-frontend", null, {
            after: [
                {
                    id: "demo-task-1",
                    num: 1,
                    title: "Spec: Cart total in the header",
                    state: "open",
                    kind: "spec",
                    doc: "",
                },
            ],
            requested_by_kind: "person",
            request_text: "Can you show the cart total in the header too?",
        }),
        task("demo-task-3", 3, "Research: Cart state and header props", "research", "claimed", "web-frontend", "web-frontend", {
            branch: "team/header-research",
        }),
        task("demo-task-4", 4, "Build: Show the cart total in the header", "build", "claimed", "web-frontend", "web-frontend", {
            branch: "team/header-cart-total",
            requested_by_kind: "person",
            request_text: "Can you show the cart total in the header too?",
        }),
    ];
}

function seedTaskListWaiting(now: number, agentOf: (slug: string) => Obj): Obj[] {
    return [
        kanbanTask(
            now,
            agentOf,
            "demo-task-5",
            5,
            "Build: Stub the payment provider in tests",
            "build",
            "blocked",
            "endpoint-tests",
            "endpoint-tests",
            {
                branch: "team/cart-tests",
                question: "Which payment provider should the tests stub?",
                note: "Waiting for the person's choice: Stripe, PayPal, or a manual test double.",
            },
            { question: "Which payment provider should the tests stub?" }
        ),
    ];
}

function seedTaskListReview(now: number, agentOf: (slug: string) => Obj): Obj[] {
    return [
        kanbanTask(now, agentOf, "demo-task-6", 6, "Build: Cart total endpoint with tax", "build", "claimed", "totals-service", "totals-service", {
            branch: "team/cart-total-endpoint",
            pr_url: "https://demo.example/acme-web/pull/142",
            pr: { merged_at: null, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-142",
                    url: "https://demo.example/acme-web/pull/142",
                    title: "Add /cart/total endpoint with tax",
                    state: "open",
                    draft: false,
                    author: "totals-service",
                    reviewers: [{ kind: "agent", name: "web-frontend", state: "approved", at: now - 300_000 }],
                    review_decision: "approved",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "queue",
                    updated_at: now - 180_000,
                },
            ],
        }),
    ];
}

function seedTaskListDone(now: number, agentOf: (slug: string) => Obj): Obj[] {
    return [
        kanbanTask(now, agentOf, "demo-task-7", 7, "Build: Cart badge pluralization", "build", "done", "web-frontend", "web-frontend", {
            branch: "team/cart-badge",
            pr_url: "https://demo.example/acme-web/pull/139",
            pr: { merged_at: now - 2 * 24 * 60 * 60_000, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-139",
                    url: "https://demo.example/acme-web/pull/139",
                    title: "Pluralize the cart badge",
                    state: "merged",
                    draft: false,
                    author: "web-frontend",
                    reviewers: [{ kind: "agent", name: "totals-service", state: "approved", at: now - 2 * 24 * 60 * 60_000 }],
                    review_decision: "approved",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "none",
                    updated_at: now - 2 * 24 * 60 * 60_000,
                },
            ],
        }),
        kanbanTask(now, agentOf, "demo-task-8", 8, "Build: Product catalog page", "build", "done", "totals-service", "totals-service", {
            branch: "team/catalog",
            pr_url: "https://demo.example/acme-web/pull/128",
            pr: { merged_at: now - 8 * 24 * 60 * 60_000, released_in: "1.4.2", released_at: now - 6 * 24 * 60 * 60_000 },
            prs: [
                {
                    id: "pr-128",
                    url: "https://demo.example/acme-web/pull/128",
                    title: "Product catalog page",
                    state: "merged",
                    draft: false,
                    author: "totals-service",
                    reviewers: [{ kind: "agent", name: "readme-writer", state: "approved", at: now - 8 * 24 * 60 * 60_000 }],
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

function applyStoryToTasks(tasks: Obj[], agentOf: (slug: string) => Obj, story?: DemoStoryState): void {
    if (story?.movedCard) {
        const moved = tasks.find((t) => t.id === "demo-task-2");
        if (moved) {
            const holder = agentOf("web-frontend");
            moved.v = "v2-moved";
            moved.state = "claimed";
            moved.attempts = 1;
            moved.claimed_by = holder.name as string;
            moved.claimed_by_uid = holder.uid as string;
            moved.claimed_by_name = holder.display as string;
            moved.holder = holder;
            moved.card = {
                ...(moved.card as Obj),
                branch: "team/header-cart-total",
                note: "Started from the board in the demo.",
            };
        }
    }
    if (story?.paymentProvider) {
        const answered = tasks.find((t) => t.id === "demo-task-5");
        if (answered) {
            const holder = agentOf("endpoint-tests");
            answered.v = "v5-answered";
            answered.state = "claimed";
            answered.attempts = 1;
            answered.question = "";
            answered.claimed_by = holder.name as string;
            answered.claimed_by_uid = holder.uid as string;
            answered.claimed_by_name = holder.display as string;
            answered.holder = holder;
            answered.card = {
                ...(answered.card as Obj),
                question: "",
                note: `Using ${story.paymentProvider} for the test stub.`,
            };
        }
    }
}

export function seedKanban(now = Date.now(), story?: DemoStoryState): Obj {
    const agents = AGENTS.map((a) => kanbanAgent(a.slug, a.state));
    const agentOf = (slug: string) => agents.find((a) => a.name === slug)!;
    const tasks = [
        ...seedTaskListEarly(now, agentOf),
        ...seedTaskListWaiting(now, agentOf),
        ...seedTaskListReview(now, agentOf),
        ...seedTaskListDone(now, agentOf),
    ];
    applyStoryToTasks(tasks, agentOf, story);
    const boardInfo = {
        id: DEMO.board,
        slug: DEMO.boardSlug,
        name: DEMO.boardName,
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
export function seedStageCounts(now = Date.now(), story?: DemoStoryState): Obj {
    const board = seedKanban(now, story) as { tasks: Array<{ state: string; kind: string; card: Obj }>; board: string };
    const sources = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];
    // A card is in Spec'd only after a research card it followed is done; otherwise a waiting card is Backlog.
    const isSpecd = (t: { card: Obj }) => {
        const after = Array.isArray(t.card.after) ? (t.card.after as Array<{ kind?: string; state?: string }>) : [];
        const research = after.filter((a) => {
            const kind = String(a?.kind ?? "").toLowerCase();
            return kind === "spec" || kind === "research";
        });
        return research.length > 0 && after.every((a) => a?.state === "done" || a?.state === "cancelled") && research.some((a) => a?.state === "done");
    };
    const count = (source: string) => {
        if (source === "backlog") return board.tasks.filter((t) => (t.state === "open" || t.state === "held") && !isSpecd(t)).length;
        if (source === "specd") return board.tasks.filter((t) => (t.state === "open" || t.state === "held") && isSpecd(t)).length;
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
            stage: source,
            count: count(source),
            held: 0,
            oldest_updated_at: null,
            median_tokens: null,
        })),
    };
}
