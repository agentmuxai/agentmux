// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { SeatSummary } from "@/types/rpc/SeatSummary";
import appWidgets from "../../../crates/srv-core/src/config/widgets.json";

/** Invented ids and story data for the acme-web landing story. Nothing here is a real host, person, project, or fleet name. */
export const DEMO = {
    client: "demo-client",
    window: "demo-window",
    workspace: "demo-ws",
    tab: "demo-tab",
    layout: "demo-layout",
    productTab: "demo-tab-product",
    productLayout: "demo-layout-product",
    productEditor: "block-product-editor",
    productFile: "/acme-product/docs/checkout-plan.md",
    platformTab: "demo-tab-platform",
    platformLayout: "demo-layout-platform",
    swarm: "block-swarm",
    kanban: "block-kanban",
    board: "demo-board",
    boardSlug: "acme-web",
    agentBlock: "demo-agent-foreman",
    /** The agent that loads with the open question. */
    askerBlock: "demo-agent-totals-service",
    editorFile: "/acme-web/src/components/Header.tsx",
    product: "acme-web",
    boardName: "Acme Web",
} as const;

type Obj = Record<string, unknown>;

/** The size the app gives a pane (frontend/layout/lib/types.ts). */
const DefaultNodeSize = 10;

/** The agent in the second pane tab: it is mid-task and waits on the visitor's answer. */
export const ASKER = "totals-service";

/** Story branches the visitor's own actions can take in the in-memory demo. */
export type DemoStoryState = {
    /** The payment-provider option chosen for the question the Codex agent asks. */
    paymentProvider: string | null;
    /** The one named Kanban card was dragged to its agent. */
    movedCard: boolean;
    /** How far the crew has carried on since the answer: 0 none, 1 told, 2 stub written, 3 tests pass, 4 in review. */
    phase?: number;
    /** Where the visitor's drags left waiting cards, by card id. */
    moves?: Record<string, { agent: string; rank?: number }>;
    /** Cards the visitor started on an agent, by card id. */
    started?: Record<string, string>;
    /** The agents the visitor shut down, by slug. */
    stopped?: string[];
    /** The agents whose turn is running now, by slug. */
    busy?: string[];
    /** Follow-ups the agents' turns filed on the board, by title. */
    filed?: string[];
    /** The visitor closed the payment question without answering it. */
    dismissed?: boolean;
    /** The visitor stopped the work that followed the answer. */
    halted?: boolean;
};

function row(otype: string, oid: string, extra: Obj): Obj {
    return { otype, oid, version: 1, meta: {}, ...extra };
}

function leaf(id: string, blockId: string): Obj {
    // A child of a row is a column, the same way a stored layout tree is.
    return { id, flexDirection: "column", size: DefaultNodeSize, data: { blockId } };
}

/**
 * A window tab's agents share one pane as pane tabs, the first of them in front. An agent pane a tab lists but no
 * layout node holds would be given a pane of its own when the app loads.
 */
function teamLeaf(id: string, tab: DemoTab): Obj {
    const stack = agentsOf(tab).map((agent) => agent.blockId as string);
    return { id, flexDirection: "column", size: DefaultNodeSize, data: { blockId: stack[0], blockStack: stack, activeBlockId: stack[0] } };
}

/**
 * The invented crew of the acme-web story: the person works with the foreman, the foreman with the lead, and the lead
 * with the workers, a specialist and a tester.
 */
export const AGENTS = [
    {
        slug: "foreman",
        name: "foreman",
        blockId: "demo-agent-foreman",
        color: "#e0808c", // colour: fixed
        provider: "claude",
        model: { id: "claude-sonnet-5-6", label: "Sonnet 5.6" },
        line: "Split the cart work and passed it on",
        seat: { role: "foreman", lead: null, area: null },
        tab: "web",
    },
    {
        slug: "totals-service",
        name: "totals-service",
        blockId: "demo-agent-totals-service",
        color: "#d89161", // colour: fixed
        provider: "codex",
        model: { id: "gpt-6-astra", label: "GPT-6-Astra" },
        line: "Waiting for your answer on the payment stub",
        seat: { role: "worker", lead: "delivery-lead", area: null },
        tab: "web",
    },
    {
        slug: "web-frontend",
        name: "web-frontend",
        blockId: "demo-agent-web-frontend",
        color: "#7c9ee8", // colour: fixed
        provider: "opencode",
        model: { id: "openai/gpt-5.6-terra", label: "GPT-5.6-Terra" },
        line: "Header shows the cart total",
        seat: { role: "worker", lead: "delivery-lead", area: null },
        tab: "web",
    },
    {
        slug: "endpoint-tests",
        name: "endpoint-tests",
        blockId: "demo-agent-endpoint-tests",
        color: "#67b58c", // colour: fixed
        provider: "hermes",
        model: { id: "gemini-3-pro", label: "Gemini 3 Pro" },
        line: "Wrote the header total test",
        seat: { role: "platform_tester", lead: "delivery-lead", area: null },
        tab: "web",
    },
    {
        slug: "delivery-lead",
        name: "delivery-lead",
        blockId: "demo-agent-delivery-lead",
        color: "#d6c168", // colour: fixed
        provider: "agy",
        model: { id: "gemini-3-pro", label: "Gemini 3 Pro" },
        line: "Split the cart total work and checked it",
        seat: { role: "leader", lead: "foreman", area: "cart and checkout" },
        tab: "web",
    },
    {
        slug: "product-lead",
        name: "product-lead",
        blockId: "demo-agent-product-lead",
        color: "#b48ad6", // colour: fixed
        provider: "claude",
        model: { id: "claude-sonnet-5-6", label: "Sonnet 5.6" },
        line: "Wrote the checkout plan",
        seat: { role: "leader", lead: "foreman", area: "product" },
        tab: "product",
    },
    {
        slug: "user-research",
        name: "user-research",
        blockId: "demo-agent-user-research",
        color: "#5fb8c4", // colour: fixed
        provider: "agy",
        model: { id: "gemini-3-pro", label: "Gemini 3 Pro" },
        line: "Read the checkout support notes",
        seat: { role: "worker", lead: "product-lead", area: null },
        tab: "product",
    },
    {
        slug: "platform-lead",
        name: "platform-lead",
        blockId: "demo-agent-platform-lead",
        color: "#9bb85c", // colour: fixed
        provider: "claude",
        model: { id: "claude-sonnet-5-6", label: "Sonnet 5.6" },
        line: "Rollback is one click now",
        seat: { role: "leader", lead: "foreman", area: "platform" },
        tab: "platform",
    },
    {
        slug: "build-engineer",
        name: "build-engineer",
        blockId: "demo-agent-build-engineer",
        color: "#d683ad", // colour: fixed
        provider: "codex",
        model: { id: "gpt-6-astra", label: "GPT-6-Astra" },
        line: "Test run is down to 4 minutes",
        seat: { role: "worker", lead: "platform-lead", area: null },
        tab: "platform",
    },
] as const;

export const AGENT_BLOCK_IDS: string[] = AGENTS.map((agent) => agent.blockId);

type DemoTab = (typeof AGENTS)[number]["tab"];
const agentsOf = (tab: DemoTab) => AGENTS.filter((agent) => agent.tab === tab);

function agentMeta(agent: (typeof AGENTS)[number]): Obj {
    return {
        view: "agent",
        controller: "cmd",
        agentId: agent.slug,
        // A launched pane carries its instance id; it is what ties the pane to its runtime row and so to its model.
        agentInstanceId: `demo-uid-${agent.slug}`,
        agentName: agent.name,
        agentProvider: agent.provider,
        agentOutputFormat: "claude-stream-json",
        agentColor: agent.color,
        "term:live_phrase": agent.line,
        "term:live_phrase_src": "agent",
        "agent:seat": seatSummary(agent),
        ...modelMeta(agent),
    };
}

/** What the line under a pane reads its model from. Claude's default already says Sonnet, which its agents run. */
function modelMeta(agent: (typeof AGENTS)[number]): Obj {
    if (agent.provider === "codex") return { "agent:runtime": { model: agent.model.id } };
    if (agent.provider === "opencode" || agent.provider === "hermes") {
        return { "agent:harness-options": { model: { config_id: "model", current: agent.model.id } } };
    }
    return {};
}

/** The seat as srv puts it on an agent pane: the pane tab, Fleet and Atlas read it from here. */
function seatSummary(agent: (typeof AGENTS)[number]): SeatSummary {
    const { role, lead, area } = agent.seat;
    return { role, qualifier: null, lead: lead ? { id: lead, name: lead } : null, area };
}

/** The objects a window needs before any view can mount: client, window, workspace, tab, layout, Fleet, Kanban. */
export function seedObjects(): Map<string, Obj> {
    // Each window tab: the agents' pane on the left, what they work from on the right.
    const windowTab = (tab: string, layout: string, name: string, crew: DemoTab, beside: { id: string; meta: Obj }): Obj[] => {
        const front = `demo-n-agent-${crew}`;
        const parentoref = `tab:${tab}`;
        return [
            // Every agent's pane belongs to its tab, so a link or "Open agent" can bring it into the layout.
            row("tab", tab, { name, layoutstate: layout, blockids: [...agentsOf(crew).map((a) => a.blockId), beside.id] }),
            row("layout", layout, {
                focusednodeid: front,
                rootnode: {
                    id: `demo-root-${crew}`,
                    flexDirection: "row",
                    size: DefaultNodeSize,
                    children: [teamLeaf(front, crew), leaf(`demo-n-beside-${crew}`, beside.id)],
                },
            }),
            row("block", beside.id, { parentoref, meta: beside.meta }),
            ...agentsOf(crew).map((agent) => row("block", agent.blockId, { parentoref, meta: agentMeta(agent) })),
        ];
    };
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
            tabids: [DEMO.tab, DEMO.productTab, DEMO.platformTab],
            pinnedtabids: [],
            activetabid: DEMO.tab,
        }),
        // The story is on the first tab: its crew beside the board the open question is on.
        ...windowTab(DEMO.tab, DEMO.layout, DEMO.boardName, "web", { id: DEMO.kanban, meta: { view: "kanban" } }),
        ...windowTab(DEMO.productTab, DEMO.productLayout, "Acme Product", "product", {
            id: DEMO.productEditor,
            meta: { view: "editor", file: DEMO.productFile },
        }),
        ...windowTab(DEMO.platformTab, DEMO.platformLayout, "Acme Platform", "platform", {
            id: DEMO.swarm,
            meta: { view: "swarm", "swarm:groupby": "lead" },
        }),
    ];
    return new Map(objects.map((obj) => [`${obj.otype}:${obj.oid}`, obj]));
}

/**
 * A created agent pane shows one of the story's agents, not an empty picker: the foreman, unless its pane is
 * already open, then the next one that is not. With all of them open, a second view of
 * the next teammate, in a block of its own.
 */
export function seededCreatedBlock(def: unknown, shown: Set<string> = new Set(), made = 0): { oid?: string; meta: Obj } | null {
    const meta = (def as { meta?: Obj } | null)?.meta ?? {};
    if (meta.view !== "agent") return null;
    const free = AGENTS.find((a) => !shown.has(a.blockId));
    // With every agent open, a second view of a teammate: never of the foreman, of which there is one, nor of the
    // agent with the open question, which would then be asked twice.
    const crew = AGENTS.filter((a) => a.slug !== "foreman" && a.slug !== ASKER);
    const agent = free ?? crew[made % crew.length];
    return { ...(free ? { oid: free.blockId } : {}), meta: { ...meta, ...agentMeta(agent) } };
}

function isoAt(now: number, minutesAgo: number): string {
    return new Date(now - minutesAgo * 60_000).toISOString();
}

/** A message from one agent of the crew to another, as the pane shows it. */
export function fromAgent(from: string, to: string, body: string, timestamp: string): Obj {
    const marker = `[JEKT:FROM=${from} TO=${to} TIER=coord DELIVERY=host TRUST=host-verified MSGID=demo-${from}-${to} PRIORITY=normal]`;
    return { type: "user", message: { role: "user", content: `${marker}\n${body}\n[/JEKT]` }, timestamp };
}

function toolRun(name: string, id: string, params: Obj, duration: number, result?: Obj): Obj[] {
    return [
        { type: "tool_call", tool: name, id, params },
        { type: "tool_result", tool: name, id, status: "success", duration, ...(result ? { result } : {}) },
    ];
}

/** The front pane's transcript: finished, ordinary work, ready for whatever the visitor types. */
export function seedAgentLines(now = Date.now()): string[] {
    const raws: Obj[] = [
        {
            type: "user",
            message: { role: "user", content: "Can you show the cart total in the header, with tests?" },
            timestamp: isoAt(now, 42),
        },
        {
            type: "text",
            content: "I've handed it to delivery-lead, who leads the cart work. I'll come back when something needs your call.",
        },
        fromAgent("delivery-lead", "foreman", "The header total is in and its test is written. The endpoint is next.", isoAt(now, 5)),
        // The app files messages between agents apart from the transcript, so the foreman says what it was told.
        { type: "text", content: "\n\ndelivery-lead says the header total is in and tested. The endpoint is next." },
        { type: "result", subtype: "success" },
    ];
    return raws.map((raw) => JSON.stringify(raw));
}

/** The last phase of the story: the tests are written, they pass, and the card is in review. */
export const STORY_DONE = 4;

/** The payment question is on screen: nobody has answered or closed it. */
export const questionOpen = (story?: DemoStoryState): boolean => !story?.paymentProvider && !story?.dismissed;

/** The answer is in and the work that follows it is still going. */
export const storyRunning = (story?: DemoStoryState): boolean =>
    Boolean(story?.paymentProvider) && (story?.phase ?? STORY_DONE) < STORY_DONE && !story?.halted;

const stubFile = (provider: string) =>
    `tests/${provider === "Manual test double" ? "payment-double" : provider.toLowerCase()}.stub.ts`;

/** What the person reads after the answer, up to `phase`. */
function replyLines(provider: string, phase: number): Obj[] {
    const lines: Obj[] = [
        { type: "tool_result", tool: "AskUserQuestion", id: "demo-tool-ask", status: "success", duration: 0.4, result: provider },
        { type: "text", content: `Using ${provider} as the test stub. Writing it now.` },
    ];
    if (phase >= 2) lines.push(...toolRun("Bash", "demo-tool-stub", { command: "git diff --stat" }, 0.3, { stdout: ` ${stubFile(provider)} | 5 +++++\n 1 file changed, 5 insertions(+)\n` }));
    if (phase >= 3) lines.push(...toolRun("Bash", "demo-tool-run", { command: "npm test -- cart" }, 6.2, { stdout: "\u2713 cart total (12 tests)\n\nTests  12 passed (12)\n" }));
    if (phase >= STORY_DONE) {
        // colour: fixed (a pull request reference in demo copy, not a colour)
        lines.push({ type: "text", content: "\n\nAll 12 cart total tests pass. Pull request #143 is up, and the card is in Review for you." });
        // The turn ends here; without it a live pane stays on "Working\u2026".
        lines.push({ type: "result", subtype: "success" });
    }
    return lines;
}

/** The Codex agent's transcript: its task, the work so far, and the one decision it needs from the person. */
function askerLines(now: number, story?: DemoStoryState): Obj[] {
    const lines: Obj[] = [
        fromAgent("delivery-lead", ASKER, "Add GET /cart/total with tax, with its tests.", isoAt(now, 30)),
        { type: "text", content: "On it." },
        ...toolRun("Bash", "demo-tool-endpoint", { command: "git diff --stat" }, 0.3, { stdout: " src/api/cart.ts | 9 ++++++---\n 1 file changed, 6 insertions(+), 3 deletions(-)\n" }),
        { type: "text", content: "The endpoint is up for review. Its tests still need one decision from you: which payment provider should they stub?" },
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
    if (story?.paymentProvider) lines.push(...replyLines(story.paymentProvider, story.phase ?? STORY_DONE));
    return lines;
}

/** The tester's transcript: the work its lead ordered, finished. */
function testerLines(now: number): Obj[] {
    return [
        fromAgent("delivery-lead", "endpoint-tests", "Write tests for the cart total in the header.", isoAt(now, 30)),
        { type: "text", content: "I'll cover the header total." },
        ...toolRun("Write", "demo-tool-tests", { file_path: "/acme-web/tests/cart.test.ts" }, 0.2),
        { type: "text", content: "The header test is ready and passes." },
        { type: "result", subtype: "success" },
    ];
}

/** What each of the others was told, and by whom. */
const CREW_WORK: Record<string, { from: string; told: string; says: string }> = {
    "delivery-lead": {
        from: "foreman",
        told: "Show the cart total in the header, with tests.",
        says: "I've split it: web-frontend takes the header, totals-service the endpoint, endpoint-tests the tests. I check each one and report back.",
    },
    "web-frontend": {
        from: "delivery-lead",
        told: "Show the cart total in the header.",
        says: "Header.tsx shows the total now. I've reported it to delivery-lead.",
    },
    "product-lead": {
        from: "foreman",
        told: "Write down what checkout should do next.",
        says: "The plan is in the document beside you: the cart total first, then saved carts, then gift cards. Tell me if that order is wrong.",
    },
    "user-research": {
        from: "product-lead",
        told: "What do shoppers trip on at checkout?",
        says: "In the support notes, the most common complaint is a total that only shows at the last step. That is why the header total comes first.",
    },
    "platform-lead": {
        from: "foreman",
        told: "Make the checkout deploy safe to roll back.",
        says: "Every deploy now keeps the previous build, so going back is one click. I tried it on staging.",
    },
    "build-engineer": {
        from: "platform-lead",
        told: "Cut the test run time.",
        says: "The test run is down from 9 minutes to 4: the cart tests now run in parallel.",
    },
};

/** The transcript of a pane other than the foreman's. */
export function seedNeutralAgentLines(now = Date.now(), blockId = "", story?: DemoStoryState): string[] {
    const slug = AGENTS.find((a) => a.blockId === blockId)?.slug ?? "web-frontend";
    if (slug === ASKER) return askerLines(now, story).map((line) => JSON.stringify(line));
    if (slug === "endpoint-tests") return testerLines(now).map((line) => JSON.stringify(line));
    const work = CREW_WORK[slug] ?? CREW_WORK["web-frontend"];
    const raws: Obj[] = [
        fromAgent(work.from, slug, work.told, isoAt(now, 60)),
        { type: "text", content: work.says },
        { type: "result", subtype: "success" },
    ];
    return raws.map((raw) => JSON.stringify(raw));
}

/** What an agent is doing now. */
function liveState(agent: (typeof AGENTS)[number], story?: DemoStoryState): string {
    if (story?.stopped?.includes(agent.slug)) return "stopped";
    if (agent.slug === ASKER && questionOpen(story)) return "waiting_on_user";
    if (story?.busy?.includes(agent.slug) || (agent.slug === ASKER && storyRunning(story))) return "working";
    return "idle";
}

/** Every agent's live row: what the status bar counts and what "Open agent" looks the pane up in. */
export function seedRuntime(story?: DemoStoryState): Obj[] {
    return AGENTS.map((agent) => {
        return {
            agent_id: `demo-uid-${agent.slug}`,
            state: liveState(agent, story),
            block_id: agent.blockId,
            desired: "running",
            name: agent.name,
            provider: agent.provider,
            model_id: agent.model.id,
            model_label: agent.model.label,
            model_source: "effective",
            // No icon of its own, so the palette draws the provider's logo.
            icon: "",
            color: agent.color,
            runtime: "host",
        };
    });
}

/** The invented files the read-only Editor opens: the Web tab's header and the Product tab's plan. */
export function seedEditorFile(path: string = DEMO.editorFile): { path: string; content: string } {
    if (path === DEMO.productFile) {
        return {
            path,
            content: [
                "# Acme checkout: what comes next",
                "",
                "## Now",
                "- Show the cart total in the header, with tax.",
                "",
                "## Next",
                "- Saved carts, so a shopper can come back to one.",
                "- Gift cards at checkout.",
                "",
                "## Not yet",
                "- A second currency. It waits for the first order from abroad.",
                "",
            ].join("\n"),
        };
    }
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
            ASKER,
            ASKER,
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
                    reviewers: [{ kind: "agent", name: "delivery-lead", state: "approved", at: now - 8 * 24 * 60 * 60_000 }],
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

/** The follow-ups the agents' turns filed, waiting for anyone. */
function filedTasks(now: number, agentOf: (slug: string) => Obj, story?: DemoStoryState): Obj[] {
    return (story?.filed ?? []).map((title, at) => kanbanTask(now, agentOf, `demo-task-filed-${at + 1}`, 9 + at, `Build: ${title}`, "build", "open", null, null));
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
            const holder = agentOf(ASKER);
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
                    author: ASKER,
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
    // An agent waiting on an answer is still on its task.
    const onTask = ["working", "waiting_on_user"];
    const agents = agentsOf("web").map((a) => kanbanAgent(a.slug, onTask.includes(liveState(a, story)) ? "working" : "idle"));
    const agentOf = (slug: string) => agents.find((a) => a.name === slug)!;
    const tasks = [
        ...seedTaskListEarly(now, agentOf),
        ...seedTaskListWaiting(now, agentOf),
        ...seedTaskListReview(now, agentOf),
        ...seedTaskListDone(now, agentOf),
        ...filedTasks(now, agentOf, story),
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
        agent_colors: Object.fromEntries(agentsOf("web").map((a) => [`demo-uid-${a.slug}`, a.color])),
        stamp: now,
        now,
        task_total: tasks.length,
        task_limit: 100,
        names: Object.fromEntries(agentsOf("web").map((a) => [`demo-uid-${a.slug}`, a.name])),
    };
}

type AppWidgetId = keyof typeof appWidgets;

/** A widget's name and icon are the app's own (widgets.json), so a rename there reaches the demo. */
export function appWidget(id: AppWidgetId): { label: string; icon: string } {
    const { label, icon } = appWidgets[id];
    return { label, icon };
}

/** A widget for every view the demo offers, so the bar and the "+" menu list them all. */
export function spikeWidgets(): Record<string, Obj> {
    const entry = (id: AppWidgetId, view: string, order: number, meta: Obj = {}, extra: Obj = {}): [string, Obj] => [
        id,
        {
            ...appWidget(id),
            "display:pinned": true,
            "display:order": order,
            blockdef: { meta: { view, ...meta } },
            ...extra,
        },
    ];
    const one = { singleton: true };
    return Object.fromEntries([
        entry("defwidget@agent", "agent", 1, { controller: "cmd" }),
        entry("defwidget@swarm", "swarm", 2, { "swarm:groupby": "lead" }, one),
        entry("defwidget@kanban", "kanban", 3, {}, one),
        entry("defwidget@atlas", "atlas", 4, {}, one),
        entry("defwidget@drone", "drone", 5, {}, one),
        entry("defwidget@memory", "memory", 6),
        entry("defwidget@editor", "editor", 7, { file: DEMO.editorFile }),
        entry("defwidget@terminal", "term", 8, { controller: "shell" }),
        entry("defwidget@help", "help", 9, {}, one),
    ]);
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
