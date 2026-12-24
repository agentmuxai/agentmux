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

/** The size the app gives a pane (frontend/layout/lib/types.ts). */
const DefaultNodeSize = 10;

/** Story branches the visitor's own actions can take in the in-memory demo. */
export type DemoStoryState = {
    /** The payment-provider option chosen for the tests agent's question. */
    paymentProvider: string | null;
    /** The one named Kanban card was dragged to its agent. */
    movedCard: boolean;
    /** How far the tests agent has carried on since the answer: 0 none, 1 told, 2 stub written, 3 tests pass, 4 in review. */
    phase?: number;
    /** Where the visitor's drags left waiting cards, by card id. */
    moves?: Record<string, { agent: string; rank?: number }>;
    /** Cards the visitor started on an agent, by card id. */
    started?: Record<string, string>;
    /** The agents the visitor shut down, by slug. */
    stopped?: string[];
};

function row(otype: string, oid: string, extra: Obj): Obj {
    return { otype, oid, version: 1, meta: {}, ...extra };
}

function leaf(id: string, blockId: string): Obj {
    // A child of a row is a column, the same way a stored layout tree is.
    return { id, flexDirection: "column", size: DefaultNodeSize, data: { blockId } };
}

/**
 * The first pane holds every agent as a pane tab, the tests agent in front. An agent pane a tab lists but no layout
 * node holds would be given a pane of its own when the app loads.
 */
function teamLeaf(id: string): Obj {
    const tests = DEMO.agentBlock as string;
    const stack = [tests, ...AGENT_BLOCK_IDS.filter((block) => block !== tests)];
    return { id, flexDirection: "column", size: DefaultNodeSize, data: { blockId: tests, blockStack: stack, activeBlockId: tests } };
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
        focusednodeid: "demo-n-agent",
        // The team at work: the agent with the open question beside the board it is on.
        rootnode: {
            id: "demo-root",
            flexDirection: "row",
            size: DefaultNodeSize,
            children: [teamLeaf("demo-n-agent"), leaf("demo-n-kanban", DEMO.kanban)],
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
            // Every agent's pane belongs to the tab, so a link or "Open agent" can bring it into the layout.
            blockids: [...AGENT_BLOCK_IDS, DEMO.kanban],
        }),
        layout,
        row("block", DEMO.kanban, { parentoref: `tab:${DEMO.tab}`, meta: { view: "kanban" } }),
        ...AGENTS.map((agent) => row("block", agent.blockId, { parentoref: `tab:${DEMO.tab}`, meta: agentMeta(agent) })),
    ];
    return new Map(objects.map((obj) => [`${obj.otype}:${obj.oid}`, obj]));
}

/**
 * A created agent pane shows one of the story's agents, not an empty picker: the tests agent, which holds the
 * question, unless its pane is already open, then the next one that is not. With all five open, a second view of
 * the next teammate, in a block of its own.
 */
export function seededCreatedBlock(def: unknown, shown: Set<string> = new Set(), made = 0): { oid?: string; meta: Obj } | null {
    const meta = (def as { meta?: Obj } | null)?.meta ?? {};
    if (meta.view !== "agent") return null;
    const tests = AGENTS.find((a) => a.slug === "endpoint-tests")!;
    const free = [tests, ...AGENTS].find((a) => !shown.has(a.blockId));
    const agent = free ?? AGENTS[made % AGENTS.length];
    return { ...(free ? { oid: free.blockId } : {}), meta: { ...meta, ...agentMeta(agent) } };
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
    if (story?.paymentProvider) raws.push(...replyLines(story.paymentProvider, story.phase ?? STORY_DONE));
    return raws.map((raw) => JSON.stringify(raw));
}

/** The last phase of the story: the tests are written, they pass, and the card is in review. */
export const STORY_DONE = 4;

/** What the tests agent says and does after the answer, up to `phase`. */
function replyLines(provider: string, phase: number): Obj[] {
    const stub = `tests/${provider === "Manual test double" ? "payment-double" : provider.toLowerCase()}.stub.ts`;
    const tool = (name: string, id: string, params: Obj, duration: number, result?: Obj): Obj[] => [
        { type: "tool_call", tool: name, id, params },
        { type: "tool_result", tool: name, id, status: "success", duration, ...(result ? { result } : {}) },
    ];
    const lines: Obj[] = [
        { type: "tool_result", tool: "AskUserQuestion", id: "demo-tool-ask", status: "success", duration: 0.4, result: provider },
        { type: "text", content: `Using ${provider} as the test stub. Writing it now, then the cart total tests.` },
    ];
    if (phase >= 2) lines.push(...tool("Bash", "demo-tool-stub", { command: "git diff --stat" }, 0.3, { stdout: ` ${stub} | 5 +++++\n 1 file changed, 5 insertions(+)\n` }));
    if (phase >= 3) {
        lines.push(...tool("Bash", "demo-tool-run", { command: "npm test -- cart" }, 6.2, { stdout: "\u2713 cart total (12 tests)\n\nTests  12 passed (12)\n" }));
        lines.push({ type: "text", content: "All 12 cart total tests pass. Opening a pull request." });
    }
    if (phase >= STORY_DONE) {
        // colour: fixed (a pull request reference in demo copy, not a colour)
        lines.push({ type: "text", content: "\n\nPull request #143 is up and the card is in Review." });
        // The turn ends here; without it a live pane stays on "Working…".
        lines.push({ type: "result", subtype: "success" });
    }
    return lines;
}

/** A neutral transcript for the other seeded role agents; only endpoint-tests carries the pending question. */
export function seedNeutralAgentLines(now = Date.now()): string[] {
    const raws: Obj[] = [
        {
            type: "user",
            message: { role: "user", content: "Can you show the cart total in the header too?" },
            timestamp: isoAt(now, 60),
        },
        { type: "text", content: "I'll keep this lane scoped to the cart-total change and report on the board.\n\nThe work is in progress; no decision is waiting on the person in this lane." },
    ];
    return raws.map((raw) => JSON.stringify(raw));
}

/** Every agent's live row: what the status bar counts and what "Open agent" looks the pane up in. */
export function seedRuntime(story?: DemoStoryState): Obj[] {
    return AGENTS.map((agent) => {
        const asking = agent.slug === "endpoint-tests" && !story?.paymentProvider;
        const done = agent.slug === "endpoint-tests" && (story?.phase ?? 0) >= STORY_DONE;
        return {
            agent_id: `demo-uid-${agent.slug}`,
            state: story?.stopped?.includes(agent.slug) ? "stopped" : asking ? "waiting_on_user" : done ? "idle" : agent.state,
            block_id: agent.blockId,
            desired: "running",
            name: agent.name,
            provider: agent.provider,
            // No icon of its own, so the palette draws the provider's logo.
            icon: "",
            color: agent.color,
            runtime: "host",
        };
    });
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
    for (const [id, move] of Object.entries(story?.moves ?? {})) {
        const task = tasks.find((t) => t.id === id);
        if (!task || task.state !== "open") continue;
        const target = move.agent ? agentOf(move.agent) : null;
        task.v = `${String(task.v)}-${move.agent}-${move.rank ?? ""}`;
        task.target_agent = target?.name ?? "";
        task.target_agent_uid = target?.uid ?? "";
        task.target_agent_name = target?.display ?? "";
        if (move.rank != null) task.card = { ...(task.card as Obj), rank: move.rank };
    }
    for (const [id, name] of Object.entries(story?.started ?? {})) {
        const task = tasks.find((t) => t.id === id);
        if (!task || task.state !== "open") continue;
        const holder = agentOf(name);
        Object.assign(task, { v: `${String(task.v)}-started`, state: "claimed", attempts: 1, holder });
        Object.assign(task, { target_agent: holder.name, target_agent_uid: holder.uid, target_agent_name: holder.display });
        Object.assign(task, { claimed_by: holder.name, claimed_by_uid: holder.uid, claimed_by_name: holder.display });
        task.card = { ...(task.card as Obj), branch: `team/card-${String(task.id).split("-").pop()}`, note: "Started from the board in the demo." };
    }
    if (story?.paymentProvider) {
        const answered = tasks.find((t) => t.id === "demo-task-5");
        if (answered) {
            const holder = agentOf("endpoint-tests");
            const phase = story.phase ?? STORY_DONE;
            answered.v = `v5-answered-${phase}`;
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
            if (phase >= STORY_DONE) Object.assign(answered, inReview(answered, Date.now()));
        }
    }
}

/** The answered card once its pull request is open: the fields that put it in Review. */
function inReview(task: Obj, now: number): Obj {
    const url = "https://demo.example/acme-web/pull/143";
    return {
        card: {
            ...(task.card as Obj),
            note: "",
            pr_url: url,
            pr: { merged_at: null, released_in: null, released_at: null },
            prs: [
                {
                    id: "pr-143",
                    url,
                    title: "Stub the payment provider in the cart tests",
                    state: "open",
                    draft: false,
                    author: "endpoint-tests",
                    reviewers: [],
                    review_decision: "",
                    checks: [{ name: "tests", state: "success" }],
                    mergeable: "clean",
                    waits_on: "review",
                    updated_at: now,
                },
            ],
        },
    };
}

/** One card with a short invented history, for the drawer. */
export function seedTaskDetail(id: string, now = Date.now(), story?: DemoStoryState): Obj | null {
    const board = seedKanban(now, story) as { tasks: Obj[] };
    const task = board.tasks.find((t) => t.id === id);
    if (!task) return null;
    const events: Obj[] = [];
    const add = (minutesAgo: number, kind: string, actor: string, from: string, to: string, body = "") =>
        events.push({ id: events.length + 1, work_id: id, at: now - minutesAgo * 60_000, actor, actor_kind: actor === "operator" ? "operator" : "agent", kind, from_state: from, to_state: to, body });
    const holder = String(task.claimed_by_name ?? task.target_agent ?? "");
    add(34, "created", "operator", "", "open");
    if (task.state !== "open") add(21, "claimed", holder, "open", "claimed");
    if (id === "demo-task-5") {
        add(5, "asked", holder, "claimed", "blocked", "Which payment provider should the tests stub?");
        if (story?.paymentProvider) add(0, "answered", "operator", "blocked", "claimed", story.paymentProvider);
        // colour: fixed (a pull request reference in demo copy, not a colour)
        if (story?.paymentProvider && (story.phase ?? STORY_DONE) >= STORY_DONE) add(0, "submitted", holder, "claimed", "claimed", "Pull request #143");
    } else if (task.state === "done") {
        add(12, "completed", holder, "claimed", "done", "Merged.");
    }
    return { task, events };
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

/** A widget for every view the demo offers, so the bar and the "+" menu list them all. */
export function spikeWidgets(): Record<string, Obj> {
    const entry = (view: string, label: string, icon: string, order: number, meta: Obj = {}, extra: Obj = {}): Obj => ({
        label,
        icon,
        "display:pinned": true,
        "display:order": order,
        blockdef: { meta: { view, ...meta } },
        ...extra,
    });
    const one = { singleton: true };
    return {
        "defwidget@agent": entry("agent", "Agent", "robot", 1, { controller: "cmd" }),
        "defwidget@swarm": entry("swarm", "Swarm", "people-group", 2, {}, one),
        "defwidget@kanban": entry("kanban", "Kanban", "table-columns", 3, {}, one),
        "defwidget@atlas": entry("atlas", "Atlas", "map", 4, {}, one),
        "defwidget@drone": entry("drone", "Drone", "diagram-project", 5, {}, one),
        "defwidget@memory": entry("memory", "Memory", "brain", 6),
        "defwidget@editor": entry("editor", "Editor", "file-code", 7, { file: DEMO.editorFile }),
        "defwidget@terminal": entry("term", "Terminal", "terminal", 8, { controller: "shell" }),
        "defwidget@help": entry("help", "Help", "circle-question", 9, {}, one),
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
