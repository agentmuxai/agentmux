// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Move in pane's dry run: the stores it offers, the inventory a run shows, and the totals' formatting.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import fs from "node:fs";
import path from "node:path";
import * as sass from "sass";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { openAgentInNewTab } from "@/app/store/agent-runtime-live";
import { formatDay, moveInPaneTab, MoveInView } from "./move-in";
import { formatBytes } from "@/util/format-bytes";

vi.mock("@/app/store/auth-headers", () => ({ authHeaders: () => ({}) }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://srv" }));
vi.mock("@/app/store/agent-runtime-live", () => ({
    openAgentInNewTab: vi.fn(async () => undefined),
    startAgent: vi.fn(async () => undefined),
    sharedAgentRuntime: () => ({ rowOf: () => undefined }),
}));

const STORES = {
    ok: true,
    os: "linux",
    stores: [
        { id: "claude_code", label: "Claude Code", capability: "full", limitNote: "", found: true, repoLevel: false, paths: ["/home/u/.claude/projects"] },
        { id: "windsurf", label: "Windsurf", capability: "binary", limitNote: "protobuf with no public schema", found: false, repoLevel: false, paths: ["/home/u/.codeium/windsurf/cascade"] },
        { id: "aider", label: "Aider", capability: "full", limitNote: "", found: false, repoLevel: true, paths: [] },
    ],
};

const INVENTORY = {
    planId: "1-2",
    createdMs: 1_700_000_000_000,
    os: "linux",
    tools: [
        {
            tool: "claude_code",
            label: "Claude Code",
            capability: "full",
            limitNote: "",
            found: true,
            paths: ["/home/u/.claude/projects"],
            sessions: 3,
            parsed: 2,
            skipped: 1,
            bytes: 1536,
            startedMs: 1_765_000_000_000,
            endedMs: 1_765_100_000_000,
            projects: ["/work/site"],
        },
    ],
    sessions: [],
    problems: [{ tool: "codex", path: "/home/u/.codex/x.jsonl.zst", reason: "truncated" }],
    summary: { sessions: 3, parsed: 2, duplicates: 1, failed: 1, bytes: 1536, projects: 1 },
};

const ctx = (): PaneTabHostContext =>
    ({
        blockId: "move-in-1",
        meta: () => ({}),
        setMeta: () => Promise.resolve(undefined),
        isFocused: () => true,
        visibility: () => "active",
    }) as unknown as PaneTabHostContext;

const DRY_RUN = { ok: true, inventory: INVENTORY, plan: { dir: "/d/p", plan: "/d/p/plan.ndjson", inventory: "/d/p/inventory.json" } };

const TEAM = {
    ok: true,
    planId: "1-2",
    team: {
        version: 1,
        planId: "1-2",
        updatedMs: 1,
        agents: [
            {
                id: "a-1",
                domainId: "d-1",
                domainName: "Site",
                names: ["Webby", "Ada", "Bo"],
                name: "Webby",
                workspace: "/work/site",
                workspaceExists: true,
                tool: "claude_code",
                model: "claude",
                instructions: [{ text: "always use pnpm for installs", sessions: ["s1", "s2"] }],
                sessions: [
                    { tool: "claude_code", sessionId: "s1", path: "/p", cwd: "/work/site", startedMs: 1, endedMs: 2, messages: 3 },
                    { tool: "claude_code", sessionId: "s2", path: "/p", cwd: "/work/site", startedMs: 1, endedMs: 2, messages: 3 },
                ],
                private: false,
                included: true,
            },
        ],
    },
};

const TEAM_WITHOUT_SITE = { ok: true, planId: "1-2", team: { ...TEAM.team, agents: [{ ...TEAM.team.agents[0], included: false }] } };

/** Two approved agents (Webby made, Finny failed in the ready-step test below). */
const TEAM_TWO = {
    ok: true,
    planId: "1-2",
    team: {
        ...TEAM.team,
        agents: [
            ...TEAM.team.agents,
            { ...TEAM.team.agents[0], id: "a-2", name: "Finny", names: ["Finny", "Fern"], workspace: "/work/other" },
        ],
    },
};

/** One agent the ready step made. */
const READY_AGENT = {
    proposedId: "a-1",
    domainId: "d-1",
    domainName: "Site",
    definitionId: "def-1",
    slug: "webby",
    name: "Webby",
    provider: "claude",
    workspace: "/work/site",
    workspaceCreated: false,
    instanceStubId: "stub-1",
    sessions: [],
    createdMs: 5,
};

const READY = { version: 1, planId: "1-2", createdMs: 5, undoneMs: null, agents: [READY_AGENT] };

let status: unknown = { ok: true, inventory: null };
/** The bodies the pane posted to the dry-run route. */
let dryRunBodies: Record<string, unknown>[] = [];

beforeEach(() => {
    status = { ok: true, inventory: null };
    dryRunBodies = [];
    vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
        const u = String(url);
        if (u.endsWith("/api/v1/move-in/inventory") && init?.body) dryRunBodies.push(JSON.parse(init.body));
        const body = u.endsWith("/api/v1/move-in/stores") ? STORES : u.endsWith("/api/v1/move-in/inventory") ? DRY_RUN : status;
        return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
    });
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
});

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("MoveInView dry run", () => {
    it("lists the stores with their paths and what each can give", async () => {
        const { getByText, getAllByText, getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByText("Claude Code")).toBeTruthy();
        expect(getByText("Windsurf")).toBeTruthy();
        // Windsurf has nothing here; Aider is read from the folders the person adds, so it is not "not found".
        expect(getAllByText("not found on this computer")).toHaveLength(1);
        expect(getAllByText("read from folders you add")).toHaveLength(1);
        expect(container.textContent).toContain("/home/u/.claude/projects");
        expect(container.textContent).toContain("protobuf with no public schema");
        expect(container.textContent).toContain("binary");
        // The one store found here starts checked, so the run can go.
        const run = getByRole("button", { name: "Run the dry run" }) as HTMLButtonElement;
        expect(run.disabled).toBe(false);
    });

    it("runs the dry run and shows the inventory it answers", async () => {
        const { getByText, getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        expect(getByText("Inventory")).toBeTruthy();
        expect(getByText("3 sessions · 1.5 KB · 1 projects")).toBeTruthy();
        expect(container.textContent).toContain("1 duplicates, each stored once");
        expect(container.textContent).toContain("1 could not be read");
        expect(container.querySelector(".move-in-table")).not.toBeNull();
        expect(container.querySelector(".move-in-table-wrap")).not.toBeNull();
    });

    it("gives only the start day for sessions whose reader records no end", async () => {
        status = { ok: true, inventory: { ...INVENTORY, tools: [{ ...INVENTORY.tools[0], endedMs: null }] } };
        const { container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        const cells = [...container.querySelectorAll(".move-in-table td")].map((td) => td.textContent);
        expect(cells).toContain("2025-12-06");
    });

    it("says 0, not \"not found\", for a store that is there with no session to show", async () => {
        const empty = { ...INVENTORY.tools[0], tool: "codex", label: "Codex", sessions: 0, parsed: 0, projects: [] };
        status = { ok: true, inventory: { ...INVENTORY, tools: [...INVENTORY.tools, empty] } };
        const { container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        const row = [...container.querySelectorAll(".move-in-table tbody tr")].find((r) => r.textContent?.startsWith("Codex"));
        expect([...(row?.querySelectorAll("td") ?? [])].map((c) => c.textContent)).toEqual(["0", "—", "—"]);
    });

    it("shows a run from before when the pane opens after one", async () => {
        status = { ok: true, inventory: INVENTORY };
        const { getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByText("Inventory")).toBeTruthy();
        expect(getByText("3 sessions · 1.5 KB · 1 projects")).toBeTruthy();
    });

    it("starts a run again from what the last run was given, not from every store found", async () => {
        status = { ok: true, inventory: { ...INVENTORY, consent: { model: true, tools: ["claude_code"], extraFolders: ["/w/extra"], exclusions: [] } } };
        const { getByRole, getByTestId, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        expect((getByTestId("move-in-store-claude_code") as HTMLInputElement).checked).toBe(true);
        expect((getByTestId("move-in-store-aider") as HTMLInputElement).checked).toBe(false);
        expect((getByTestId("move-in-model-toggle") as HTMLInputElement).checked).toBe(true);
        expect(container.textContent).toContain("/w/extra");
    });

    it("keeps every store ticked when the last run was given no store list", async () => {
        status = { ok: true, inventory: { ...INVENTORY, consent: { model: false, tools: [], extraFolders: ["/w/extra"], exclusions: [] } } };
        const { getByRole, getByTestId, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        expect((getByTestId("move-in-store-claude_code") as HTMLInputElement).checked).toBe(true);
        expect((getByTestId("move-in-store-aider") as HTMLInputElement).checked).toBe(true);
        expect((getByTestId("move-in-run-dry-run") as HTMLButtonElement).disabled).toBe(false);
        expect(container.textContent).toContain("/w/extra");
    });

    it("carries the excluded paths of the last run into the next one and shows them, so one can be removed", async () => {
        status = { ok: true, inventory: { ...INVENTORY, consent: { model: false, tools: ["claude_code"], extraFolders: [], exclusions: ["/w/secret", "/w/private"] } } };
        const { getByRole, getByTestId, getAllByRole } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        const shown = getByTestId("move-in-exclusions").textContent ?? "";
        expect(shown).toContain("/w/secret");
        expect(shown).toContain("/w/private");
        // One is removed on the form; the other goes into the run.
        fireEvent.click(getAllByRole("button", { name: "Remove /w/private" })[0]);
        fireEvent.click(getByTestId("move-in-run-dry-run"));
        await settle();
        expect(dryRunBodies.at(-1)?.exclusions).toEqual(["/w/secret"]);
    });

    it("applies the level the pane's zoom gives it", () => {
        const scss = fs.readFileSync(path.resolve(__dirname, "move-in.scss"), "utf8");
        expect(scss).toContain("zoom: var(--pane-zoom, 1);");
        expect(scss).toContain("flex: 1 1 auto;");
        // No rule keeps a value on one line: the inventory value cells wrap at their spaces (#50137) and the
        // domain/team flags wrap onto their own lines (#50115), so nothing's min-content holds the pane open.
        expect(scss).not.toContain("white-space: nowrap;");
        expect(scss).toContain("white-space: normal;");
        expect(scss).toContain("overflow-x: auto;");
        // A failed agent's reason and an undo note carry long folder paths: they wrap inside the panel.
        expect(scss).toContain("overflow-wrap: anywhere;");
        // A wrapped dream fact starts cleanly: the separator hangs off the fact before it, not on
        // the wrapped one, and the last fact has no trailing dot.
        expect(scss).toContain(".move-in-muted:has(+ .move-in-muted)::after");
        expect(scss).not.toContain(".move-in-muted + .move-in-muted::before");
        // #50233: the separator's space is non-breaking, so at 368-380px the dot cannot break
        // onto a line of its own. Check the compiled CSS the browser gets.
        const css = sass.compile(path.resolve(__dirname, "move-in.scss")).css;
        const rule = css.match(/\.move-in-dream-head \.move-in-muted:has\(\+ \.move-in-muted\)::after \{[^}]*\}/)?.[0] ?? "";
        expect(rule).toContain(`content: "${String.fromCharCode(0xa0)}·"`);
        expect(rule).not.toMatch(/content: " ·"/);
        // The last fact has no separator: the only ::after rule requires a
        // following muted fact, so a lone last fact gets no trailing dot.
        const style = document.createElement("style");
        style.textContent = css;
        document.head.appendChild(style);
        const rules = [...style.sheet!.cssRules] as CSSStyleRule[];
        const sep = rules.filter((r) => r.selectorText?.includes("move-in-dream-head") && r.selectorText.includes("::after"));
        document.head.removeChild(style);
        expect(sep.length).toBeGreaterThan(0);
        expect(sep.every((r) => r.selectorText.includes(":has(+ .move-in-muted)"))).toBe(true);
    });

    it("imports the sessions and shows what the run did", async () => {
        const ingest = {
            ok: true,
            planId: "1-2",
            report: {
                planId: "1-2",
                imported: 3,
                skipped: 1,
                appended: 0,
                failed: [],
                withheld: [
                    { tool: "claude_code", sessionId: "s1", path: "/p", line: 1 },
                    { tool: "claude_code", sessionId: "s2", path: "/q", line: 2 },
                ],
                bytes: 100,
            },
        };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores") ? STORES : u.endsWith("/api/v1/move-in/inventory") ? DRY_RUN : u.endsWith("/api/v1/move-in/ingest") ? ingest : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Import these sessions" }));
        await settle();
        await settle();
        expect(getByText("3 imported · 1 already there · 0 updated · 0 failed")).toBeTruthy();
        // Plural for 2, singular for 1: the count picks the dictionary's plural form, not a fixed "values".
        expect(getByText("2 secret-shaped values were withheld; they are in no stored line and no prompt")).toBeTruthy();
    });

    it("says one secret-shaped value was withheld, in the singular", async () => {
        const ingest = {
            ok: true,
            planId: "1-2",
            report: {
                planId: "1-2",
                imported: 1,
                skipped: 0,
                appended: 0,
                failed: [],
                withheld: [{ tool: "claude_code", sessionId: "s1", path: "/p", line: 1 }],
                bytes: 100,
            },
        };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores") ? STORES : u.endsWith("/api/v1/move-in/inventory") ? DRY_RUN : u.endsWith("/api/v1/move-in/ingest") ? ingest : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Import these sessions" }));
        await settle();
        await settle();
        expect(getByText("1 secret-shaped value was withheld; it is in no stored line and no prompt")).toBeTruthy();
    });

    it("groups the work by folder and keeps an edit", async () => {
        const domains = {
            version: 1,
            planId: "1-2",
            updatedMs: 1,
            domains: [
                {
                    id: "d-1",
                    name: "Site",
                    key: "/w/site",
                    folders: ["/w/site"],
                    sessions: [
                        { tool: "claude_code", sessionId: "s1", path: "/p", cwd: "/w/site", startedMs: 1, endedMs: 2, messages: 3 },
                    ],
                    firstMs: 1,
                    lastMs: 2,
                    confidence: "clear",
                    private: false,
                    skipped: false,
                },
            ],
        };
        const edited = { ...domains, domains: [{ ...domains.domains[0], skipped: true }] };
        let edited_calls = 0;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/domains/edit")
                    ? (edited_calls += 1, { ok: true, domains: edited })
                    : u.endsWith("/api/v1/move-in/domains")
                      ? { ok: true, domains }
                      : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByText, getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByText("Group my work"));
        await settle();
        await settle();
        expect((container.querySelector(".move-in-domain-name") as HTMLInputElement).value).toBe("Site");
        expect(getByText("1 session · 1 folder · 1970-01-01 to 1970-01-01")).toBeTruthy();
        const include = container.querySelector(".move-in-domain-flag input") as HTMLInputElement;
        expect(include.checked).toBe(true);
        fireEvent.click(include);
        await settle();
        expect(edited_calls).toBe(1);
        expect((container.querySelector(".move-in-domain-flag input") as HTMLInputElement).checked).toBe(false);
    });

    it("proposes the team and keeps the person's choices", async () => {
        status = { ok: true, inventory: INVENTORY, domains: null, team: null };
        let sent: { planId?: string; edit?: { op: string; id: string; value?: boolean } } | null = null;
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/team")
                  ? // Its own copy: the pane's store updates the object it was given.
                    structuredClone(TEAM)
                  : u.endsWith("/api/v1/move-in/team/edit")
                    ? ((sent = JSON.parse(init?.body ?? "{}")), TEAM_WITHOUT_SITE)
                    : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Propose my team" }));
        await settle();
        await settle();
        expect((container.querySelector(".move-in-agent-name") as HTMLInputElement).value).toBe("Webby");
        expect(container.textContent).toContain("1 of 1 chosen");
        expect(container.textContent).toContain("2 sessions · 1 correction");
        expect(container.textContent).toContain("1 instruction from repeated corrections");
        expect(container.textContent).toContain("always use pnpm for installs");
        expect(container.textContent).toContain("/work/site");
        const include = container.querySelector(".move-in-agent-flag input") as HTMLInputElement;
        fireEvent.click(include);
        await settle();
        await settle();
        expect(sent?.planId).toBe("1-2");
        expect(sent?.edit?.op).toBe("include");
        expect(sent?.edit?.value).toBe(false);
        expect(container.querySelector(".move-in-agent-skipped")).not.toBeNull();
        expect(container.textContent).toContain("0 of 1 chosen");
    });

    // #50118: saving one row must not recreate the others — a name typed (but not yet saved) in a second row,
    // and that row's focus, survive the first row's edit response.
    it("keeps a second row's unsaved name and focus when another row saves", async () => {
        const domain = (id: string, name: string) => ({
            id,
            name,
            key: `/w/${name.toLowerCase()}`,
            folders: [`/w/${name.toLowerCase()}`],
            sessions: [
                { tool: "claude_code", sessionId: `s-${id}`, path: "/p", cwd: "/w/site", startedMs: 1, endedMs: 2, messages: 3 },
            ],
            firstMs: 1,
            lastMs: 2,
            confidence: "clear",
            private: false,
            skipped: false,
        });
        const domains = { version: 1, planId: "1-2", updatedMs: 1, domains: [domain("d-1", "Site"), domain("d-2", "Blog")] };
        const edited = { ...domains, domains: [domain("d-1", "Shop"), domain("d-2", "Blog")] };
        let answerEdit!: (body: unknown) => void;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            if (u.endsWith("/api/v1/move-in/domains/edit")) {
                return new Promise((resolve) => {
                    answerEdit = (body) => resolve({ ok: true, json: () => Promise.resolve(body) });
                });
            }
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/domains")
                    ? { ok: true, domains }
                    : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByText, getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByText("Group my work"));
        await settle();
        await settle();
        const inputs = [...container.querySelectorAll<HTMLInputElement>(".move-in-domain-name")];
        expect(inputs.map((i) => i.value)).toEqual(["Site", "Blog"]);
        // Type (unsaved) in the second row and keep focus there; then rename the first row and save it.
        inputs[1].focus();
        fireEvent.input(inputs[1], { target: { value: "Blog draft" } });
        await settle();
        fireEvent.input(inputs[0], { target: { value: "Shop" } });
        fireEvent.keyDown(inputs[0], { key: "Enter" });
        await settle();
        answerEdit({ ok: true, domains: edited });
        await settle();
        await settle();
        const after = [...container.querySelectorAll<HTMLInputElement>(".move-in-domain-name")];
        expect(after[0].value).toBe("Shop");
        expect(after[1].value).toBe("Blog draft");
        expect(document.activeElement).toBe(after[1]);
    });

    it("keeps a name being typed in one team row when another row saves", async () => {
        status = { ok: true, inventory: INVENTORY, domains: null, team: null };
        const renamed = { ...TEAM_TWO, team: { ...TEAM_TWO.team, agents: [{ ...TEAM_TWO.team.agents[0], name: "Ada" }, { ...TEAM_TWO.team.agents[1] }] } };
        let answerEdit!: (body: unknown) => void;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            if (u.endsWith("/api/v1/move-in/team/edit")) {
                return new Promise((resolve) => {
                    answerEdit = (body) => resolve({ ok: true, json: () => Promise.resolve(body) });
                });
            }
            const body = u.endsWith("/api/v1/move-in/stores") ? STORES : u.endsWith("/api/v1/move-in/team") ? structuredClone(TEAM_TWO) : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Propose my team" }));
        await settle();
        await settle();
        const inputs = [...container.querySelectorAll<HTMLInputElement>(".move-in-agent-name")];
        expect(inputs.map((i) => i.value)).toEqual(["Webby", "Finny"]);
        fireEvent.input(inputs[0], { target: { value: "Ada" } });
        fireEvent.keyDown(inputs[0], { key: "Enter" });
        inputs[1].focus();
        fireEvent.input(inputs[1], { target: { value: "Fern draft" } });
        await settle();
        answerEdit(renamed);
        await settle();
        await settle();
        const after = [...container.querySelectorAll<HTMLInputElement>(".move-in-agent-name")];
        expect(after.map((i) => i.value)).toEqual(["Ada", "Fern draft"]);
        expect(document.activeElement).toBe(after[1]);
    });

    // #50119: a grouping still in flight when the person starts over ("Run again") must not restore the old
    // plan's map when its response lands — the new plan would show old sessions and hide its grouping button.
    it("drops a grouping response that lands after a reset", async () => {
        status = { ok: true, inventory: null };
        const grouped = {
            version: 1,
            planId: "1-2",
            updatedMs: 1,
            domains: [
                {
                    id: "d-1",
                    name: "Site",
                    key: "/w/site",
                    folders: ["/w/site"],
                    sessions: [
                        { tool: "claude_code", sessionId: "s1", path: "/p", cwd: "/w/site", startedMs: 1, endedMs: 2, messages: 3 },
                    ],
                    firstMs: 1,
                    lastMs: 2,
                    confidence: "clear",
                    private: false,
                    skipped: false,
                },
            ],
        };
        let answerGrouping!: (body: unknown) => void;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            if (u.endsWith("/api/v1/move-in/domains")) {
                return new Promise((resolve) => {
                    answerGrouping = (body) => resolve({ ok: true, json: () => Promise.resolve(body) });
                });
            }
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByText("Group my work"));
        await settle();
        // Start over and finish a new dry run while the grouping is still in flight (the new run resets the
        // map too), then let the old plan's response land last.
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        answerGrouping({ ok: true, domains: grouped });
        await settle();
        await settle();
        expect(container.querySelector(".move-in-domain-name")).toBeNull();
        expect(getByText("Group my work")).toBeTruthy();
    });

    it("shows a team failure in the team section, not only at the top of the pane", async () => {
        status = { ok: true, inventory: INVENTORY, domains: null, team: null };
        const grouped = {
            version: 1,
            planId: "1-2",
            updatedMs: 1,
            domains: [
                {
                    id: "d-1",
                    name: "Site",
                    key: "/w/site",
                    folders: ["/w/site"],
                    sessions: [
                        { tool: "claude_code", sessionId: "s1", path: "/p", cwd: "/w/site", startedMs: 1, endedMs: 2, messages: 3 },
                    ],
                    firstMs: 1,
                    lastMs: 2,
                    confidence: "clear",
                    private: false,
                    skipped: false,
                },
            ],
        };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/team")
                    ? { ok: false, error: "group your work into domains first" }
                    : u.endsWith("/api/v1/move-in/domains")
                      ? { ok: true, domains: grouped }
                      : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Propose my team" }));
        await settle();
        await settle();
        const inline = container.querySelector(".move-in-team .move-in-error");
        expect(inline?.textContent).toContain("group your work into domains first");
        expect(container.querySelector(".move-in > .move-in-error")).toBeNull();
        // Grouping fixes the cause, so the stale team failure clears with it — no second Propose needed.
        fireEvent.click(getByText("Group my work"));
        await settle();
        await settle();
        expect(container.querySelector(".move-in-team .move-in-error")).toBeNull();
        // A reset and a fresh run start a new plan: the old plan's failure must not reappear in its section.
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        expect(container.querySelector(".move-in-team .move-in-error")).toBeNull();
    });

    it("makes the approved agents, opens one in a tab of its own, and undoes what it made", async () => {
        const created = { ok: true, planId: "1-2", ready: READY, created: [READY_AGENT], failed: [] };
        const undone = {
            ok: true,
            planId: "1-2",
            ready: { ...READY, undoneMs: 9 },
            removed: ["Webby"],
            workspaces: [],
            notes: [],
            undone: true,
        };
        let sent: { planId?: string; keepAgents?: boolean } | null = null;
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/team")
                    ? TEAM
                    : u.endsWith("/api/v1/move-in/create")
                      ? ((sent = JSON.parse(init?.body ?? "{}")), created)
                      : u.endsWith("/api/v1/move-in/undo")
                        ? ((sent = JSON.parse(init?.body ?? "{}")), undone)
                        : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText, queryByRole, queryByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Propose my team" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Create 1 agent" }));
        await settle();
        await settle();
        expect(sent?.planId).toBe("1-2");
        expect(getByText("1 agent made")).toBeTruthy();
        // Everything approved is made, so Create rests disabled at zero remaining.
        expect((getByRole("button", { name: "Create 0 agents" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.click(getByRole("button", { name: "Open" }));
        await settle();
        expect(vi.mocked(openAgentInNewTab)).toHaveBeenCalledWith({ agent_id: "def-1", name: "Webby" });
        // jsdom has no scrollIntoView: record what the pane brings into view.
        const inView: { text: string | null; connected: boolean }[] = [];
        HTMLElement.prototype.scrollIntoView = function (this: HTMLElement) {
            inView.push({ text: this.textContent, connected: this.isConnected });
        };
        fireEvent.click(getByRole("button", { name: "Undo this move-in" }));
        await settle();
        fireEvent.click(getByRole("button", { name: "Undo and remove the agents" }));
        await settle();
        await settle();
        delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
        // The line saying what the Undo did is brought into view, on the start form it left behind.
        // It has to be in the page when it is asked: a detached element scrolls nothing.
        expect(inView.at(-1)?.connected).toBe(true);
        expect(inView.at(-1)?.text).toMatch(/Removed 1 agent and 0 folders/);
        expect(sent?.keepAgents).toBe(false);
        expect(getByText(/Removed 1 agent and 0 folders/)).toBeTruthy();
        // The record was not kept, so the plan is gone: nothing of it is offered any more.
        expect(getByRole("button", { name: "Run the dry run" })).toBeTruthy();
        expect(queryByText("1 agent made")).toBeNull();
        expect(queryByRole("button", { name: "Run again" })).toBeNull();
    });

    it("reads the plan again after an undo that could not finish, and offers nothing for the removed agents", async () => {
        status = { ok: true, inventory: INVENTORY, ready: READY };
        const partial = {
            ok: true,
            planId: "1-2",
            ready: READY,
            removed: ["Webby"],
            workspaces: [],
            notes: ["Webby's memory pass could not be undone"],
            undone: false,
        };
        const asked: string[] = [];
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            if (u.endsWith("/api/v1/move-in/status")) asked.push(JSON.parse(init?.body ?? "{}").planId ?? "");
            const body = u.endsWith("/api/v1/move-in/stores") ? STORES : u.endsWith("/api/v1/move-in/undo") ? partial : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText, queryByRole } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByRole("button", { name: "Open" })).toBeTruthy();
        fireEvent.click(getByRole("button", { name: "Undo this move-in" }));
        await settle();
        fireEvent.click(getByRole("button", { name: "Undo and remove the agents" }));
        await settle();
        await settle();
        await settle();
        expect(asked).toContain("1-2");
        expect(getByText(/memory pass could not be undone/)).toBeTruthy();
        expect(queryByRole("button", { name: "Open" })).toBeNull();
        // What could not be undone can be tried again.
        expect(getByRole("button", { name: "Undo this move-in" })).toBeTruthy();
    });

    it("asks before Run again leaves a run that made agents", async () => {
        status = { ok: true, inventory: INVENTORY, ready: READY };
        const { getByRole, getByText, queryByRole } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        expect(getByText("Run again?")).toBeTruthy();
        expect(getByText("1 agent made")).toBeTruthy();
        fireEvent.click(getByRole("button", { name: "Cancel" }));
        await settle();
        expect(getByText("1 agent made")).toBeTruthy();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        expect(getByRole("button", { name: "Run the dry run" })).toBeTruthy();
        expect(queryByRole("button", { name: "Undo this move-in" })).toBeNull();
    });

    it("opens an earlier move-in whose agents are still there", async () => {
        const asked: string[] = [];
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            if (u.endsWith("/api/v1/move-in/status")) asked.push(JSON.parse(init?.body ?? "{}").planId ?? "");
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : { ok: true, inventory: INVENTORY, earlier: [{ planId: "0-1", createdMs: 0, agents: 2 }] };
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByText("2 agents, 1970-01-01")).toBeTruthy();
        fireEvent.click(getByRole("button", { name: "Open" }));
        await settle();
        expect(asked).toContain("0-1");
    });

    it("lists no removed agent after an undo that could not finish, and offers the undo again", async () => {
        status = {
            ok: true,
            inventory: INVENTORY,
            plan: DRY_RUN.plan,
            team: TEAM.team,
            ready: { ...READY, agents: [], removed: [READY_AGENT] },
        };
        const { getByRole, queryByRole } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(queryByRole("button", { name: "Open" })).toBeNull();
        expect(getByRole("button", { name: "Undo this move-in" })).toBeTruthy();
        expect((getByRole("button", { name: "Create 0 agents" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("asks before Run again while an Undo is unfinished, with every agent already gone", async () => {
        status = { ok: true, inventory: INVENTORY, ready: { ...READY, agents: [], removed: [READY_AGENT] } };
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run again" }));
        await settle();
        expect(getByText(/Undo isn't finished/)).toBeTruthy();
    });

    it("keeps the memory passes of removed agents in view, so each can still be undone", async () => {
        const job = {
            proposedId: "a-1",
            agentName: "Webby",
            private: false,
            missingSessions: 0,
            estimate: { sessionsFound: 1, sessions: 1, tokens: 10, passes: 1 },
            state: "applied",
            ops: [],
            checks: {},
            canRun: false,
            canApply: false,
            canRevert: true,
        };
        const dreaming = { version: 1, planId: "1-2", updatedMs: 5, route: { via: "bedrock", model: "m", priced: false }, jobs: [job] };
        status = { ok: true, inventory: INVENTORY, ready: { ...READY, agents: [], removed: [READY_AGENT] }, dreaming };
        const { queryByTestId } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(queryByTestId("move-in-dream-job")).toBeTruthy();
    });

    it("lists an earlier move-in whose Undo is unfinished as that, not as agents", async () => {
        status = { ok: true, inventory: INVENTORY, earlier: [{ planId: "0-1", createdMs: 0, agents: 0 }] };
        const { getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByText("Undo not finished, 1970-01-01")).toBeTruthy();
    });

    it("says which approved agent was not made and still shows the ones that were", async () => {
        const created = {
            ok: true,
            planId: "1-2",
            ready: READY,
            created: [READY_AGENT],
            failed: [{ proposedId: "a-2", name: "Finny", reason: "another agent is already called Finny" }],
        };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/team")
                    ? TEAM_TWO
                    : u.endsWith("/api/v1/move-in/create")
                      ? created
                      : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Propose my team" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Create 2 agents" }));
        await settle();
        await settle();
        expect(getByText("Finny: another agent is already called Finny")).toBeTruthy();
        expect(getByText("1 agent made")).toBeTruthy();
        // Finny failed and is not in the ready record, so one remains and Create stays enabled for a retry.
        expect((getByRole("button", { name: "Create 1 agent" }) as HTMLButtonElement).disabled).toBe(false);
    });

    /** A pane opened on a plan whose memory pass is running; `poll` answers each later status request. */
    async function openOnARunningPass(poll: () => Promise<unknown>) {
        const estimate = { sessions: 2, sessionsFound: 2, messages: 8, trustedBytes: 1, tokens: 1, passes: 1, costLowUsd: null, costHighUsd: null };
        const job = {
            proposedId: "a-1",
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 2,
            missingSessions: 0,
            estimate,
            dreamId: "dr-1",
            state: "running",
            holdReason: "",
            error: "",
            model: "m",
            inputTokens: 0,
            outputTokens: 0,
            costUsd: null,
            canRun: false,
        };
        const running = { version: 1, planId: "1-2", updatedMs: 5, route: { via: "bedrock", model: "m", priced: false }, jobs: [job] };
        const restored = { ok: true, inventory: INVENTORY, team: TEAM.team, ready: READY, dreaming: running };
        const asked: unknown[] = [];
        let restoring = true;
        let built = false;
        vi.useFakeTimers();
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const answer = (body: unknown) => Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
            if (u.endsWith("/api/v1/move-in/dreams")) {
                const dreaming = built ? null : structuredClone(running);
                built = true;
                return answer({ ok: true, dreaming });
            }
            if (u.endsWith("/api/v1/move-in/status")) {
                if (restoring) {
                    restoring = false;
                    return answer(structuredClone(restored));
                }
                asked.push(JSON.parse(init?.body ?? "{}"));
                return poll().then(answer);
            }
            return answer(u.endsWith("/api/v1/move-in/stores") ? STORES : { ok: true });
        });
        const view = render(() => <MoveInView ctx={ctx()} />);
        await vi.advanceTimersByTimeAsync(0);
        return { ...view, asked };
    }

    it("stops polling a memory pass when the plan has no record of one", async () => {
        const { asked } = await openOnARunningPass(async () => ({ ok: true, dreaming: null }));
        await vi.advanceTimersByTimeAsync(10_000);
        expect(asked).toEqual([{ planId: "1-2" }]);
        vi.useRealTimers();
    });

    it("stops polling a memory pass once the pane is closed, with a poll still on its way", async () => {
        let fail: (reason: Error) => void = () => {};
        const { asked, unmount } = await openOnARunningPass(
            () =>
                new Promise((_, reject) => {
                    fail = reject;
                })
        );
        await vi.advanceTimersByTimeAsync(1_500);
        expect(asked).toHaveLength(1);
        unmount();
        fail(new Error("srv is restarting"));
        await vi.advanceTimersByTimeAsync(60_000);
        expect(asked).toHaveLength(1);
        vi.useRealTimers();
    });

    it("keeps polling a memory pass after a failed poll, waiting longer, and clears the error", async () => {
        let polls = 0;
        const { asked, container } = await openOnARunningPass(async () => {
            polls += 1;
            if (polls === 1) throw new Error("srv is restarting");
            return { ok: true, dreaming: null };
        });
        await vi.advanceTimersByTimeAsync(1_500);
        expect(container.textContent).toContain("srv is restarting");
        await vi.advanceTimersByTimeAsync(2_000);
        expect(asked).toHaveLength(1);
        await vi.advanceTimersByTimeAsync(1_000);
        expect(asked).toHaveLength(2);
        expect(container.textContent).not.toContain("srv is restarting");
        vi.useRealTimers();
    });

    it("shows the dreaming estimate and starts a memory pass for the agent", async () => {
        const estimate = {
            sessions: 2,
            sessionsFound: 2,
            messages: 8,
            trustedBytes: 12000,
            tokens: 4000,
            passes: 1,
            costLowUsd: 0.004,
            costHighUsd: 0.2,
        };
        const idle = {
            version: 1,
            planId: "1-2",
            updatedMs: 5,
            route: { via: "bedrock", model: "anthropic.claude-haiku-5-5", priced: true },
            jobs: [
                {
                    proposedId: "a-1",
                    domainId: "d-1",
                    agentName: "Webby",
                    agentId: "def-1",
                    workspace: "/work/site",
                    private: false,
                    sessions: 2,
                    missingSessions: 0,
                    estimate,
                    dreamId: null,
                    state: "idle",
                    holdReason: "",
                    error: "",
                    model: "",
                    inputTokens: 0,
                    outputTokens: 0,
                    costUsd: null,
                    capsHit: [],
                    ops: [],
                    checks: {},
                    reason: null,
                    canRun: true,
                    canApply: false,
                    canRevert: false,
                },
            ],
        };
        const running = {
            ...idle,
            jobs: [{ ...idle.jobs[0], dreamId: "d-9", state: "queued", canRun: false }],
        };
        status = { ok: true, inventory: INVENTORY, ready: READY, dreaming: idle };
        let sent: { planId?: string; proposedId?: string } | null = null;
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/dreams")
                ? { ok: true, planId: "1-2", dreaming: idle }
                : u.endsWith("/api/v1/move-in/dream")
                  ? ((sent = JSON.parse(init?.body ?? "{}")), { ok: true, planId: "1-2", dreaming: running, started: [{ proposedId: "a-1", name: "Webby", dreamId: "d-9" }], skipped: [] })
                  : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(getByText("Memory for your agents")).toBeTruthy();
        expect(container.textContent).toContain("2 of 2 sessions · 4000 tokens · about 1 passes");
        expect(container.textContent).toContain("estimate $0.00–$0.20; caps apply");
        expect(container.textContent).toContain("anthropic.claude-haiku-5-5");
        fireEvent.click(getByRole("button", { name: "Dream now" }));
        await settle();
        await settle();
        expect(sent?.proposedId).toBe("a-1");
        expect(sent?.planId).toBe("1-2");
        expect(container.textContent).toContain("queued");
    });

    it("refreshes the dreaming jobs after an import that follows creating the agents", async () => {
        const staleJob = {
            proposedId: "a-1",
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 1,
            missingSessions: 1,
            estimate: { sessions: 1, sessionsFound: 0, messages: 0, trustedBytes: 0, tokens: 0, passes: 0, costLowUsd: null, costHighUsd: null },
            dreamId: null,
            state: "idle",
            holdReason: "",
            error: "",
            model: "",
            inputTokens: 0,
            outputTokens: 0,
            costUsd: null,
            capsHit: [],
            ops: [],
            checks: {},
            reason: "none of this agent's sessions are in the import yet",
            canRun: false,
            canApply: false,
            canRevert: false,
        };
        const freshJob = {
            ...staleJob,
            missingSessions: 0,
            estimate: { sessions: 1, sessionsFound: 1, messages: 1, trustedBytes: 100, tokens: 50, passes: 1, costLowUsd: null, costHighUsd: null },
            reason: null,
            canRun: true,
        };
        const dreaming = (job: typeof staleJob) => ({ version: 1, planId: "1-2", updatedMs: 5, route: { via: "cli", model: "claude-sonnet-5-5", priced: false }, jobs: [job] });
        const ingest = { ok: true, planId: "1-2", report: { planId: "1-2", imported: 1, skipped: 0, appended: 0, failed: [], withheld: [], bytes: 10 } };
        status = { ok: true, inventory: INVENTORY, ready: READY, dreaming: dreaming(staleJob) };
        // The server's dreaming record is stale until the import runs, then fresh: /dreams mirrors that.
        let imported = false;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/dreams")
                ? { ok: true, planId: "1-2", dreaming: dreaming(imported ? freshJob : staleJob) }
                : u.endsWith("/api/v1/move-in/ingest")
                  ? ((imported = true), ingest)
                  : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(container.textContent).toContain("none of this agent's sessions are in the import yet");
        expect((getByRole("button", { name: "Dream now" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.click(getByRole("button", { name: "Import these sessions" }));
        await settle();
        await settle();
        await settle();
        expect(container.textContent).not.toContain("none of this agent's sessions are in the import yet");
        expect((getByRole("button", { name: "Dream now" }) as HTMLButtonElement).disabled).toBe(false);
    });

    it("says why a row can't run also after an earlier pass, but not beside a pass in flight", async () => {
        const job = (proposedId: string, state: string, reason: string) => ({
            proposedId,
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 1,
            missingSessions: 0,
            estimate: { sessions: 1, sessionsFound: 1, messages: 1, trustedBytes: 100, tokens: 50, passes: 1, costLowUsd: null, costHighUsd: null },
            dreamId: "d-7",
            state,
            holdReason: "",
            error: "",
            model: "",
            inputTokens: 0,
            outputTokens: 0,
            costUsd: null,
            capsHit: [],
            ops: [],
            checks: {},
            reason,
            canRun: false,
            canApply: false,
            canRevert: false,
        });
        const jobs = [job("a-1", "applied", "this agent's work is marked private or skipped"), job("a-2", "queued", "a pass is already queued")];
        status = { ok: true, inventory: INVENTORY, ready: READY, dreaming: { version: 1, planId: "1-2", updatedMs: 5, route: { via: "cli", model: "m", priced: false }, jobs } };
        const { container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(container.textContent).toContain("this agent's work is marked private or skipped");
        expect(container.textContent).not.toContain("a pass is already queued");
    });

    it("reads the pass list again after a domain is left out, so no row still offers its work", async () => {
        const job = {
            proposedId: "a-1",
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 1,
            missingSessions: 0,
            estimate: { sessions: 1, sessionsFound: 1, messages: 1, trustedBytes: 100, tokens: 50, passes: 1, costLowUsd: null, costHighUsd: null },
            dreamId: null,
            state: "idle",
            holdReason: "",
            error: "",
            model: "",
            inputTokens: 0,
            outputTokens: 0,
            costUsd: null,
            capsHit: [],
            ops: [],
            checks: {},
            reason: null as string | null,
            canRun: true,
            canApply: false,
            canRevert: false,
        };
        const leftOut = { ...job, sessions: 0, reason: "this agent's work is marked private or skipped, or could not be checked", canRun: false };
        const dreaming = (of: typeof job) => ({ version: 1, planId: "1-2", updatedMs: 5, route: { via: "cli", model: "claude-sonnet-5-5", priced: false }, jobs: [of] });
        const domains = (skipped: boolean) => ({
            version: 1,
            planId: "1-2",
            updatedMs: 1,
            domains: [{ id: "d-1", name: "Site", key: "/work/site", folders: ["/work/site"], sessions: [], firstMs: 1, lastMs: 2, confidence: "clear", private: false, skipped }],
        });
        status = { ok: true, inventory: INVENTORY, domains: domains(false), ready: READY, dreaming: dreaming(job) };
        let skipped = false;
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/dreams")
                ? { ok: true, planId: "1-2", dreaming: dreaming(skipped ? leftOut : job) }
                : u.endsWith("/api/v1/move-in/domains/edit")
                  ? ((skipped = true), { ok: true, domains: domains(true) })
                  : u.endsWith("/api/v1/move-in/stores")
                    ? STORES
                    : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByTestId, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect((getByRole("button", { name: "Dream now" }) as HTMLButtonElement).disabled).toBe(false);
        fireEvent.click(getByTestId("move-in-domain-include"));
        await settle();
        await settle();
        await settle();
        expect(container.textContent).toContain("marked private or skipped");
        expect((getByRole("button", { name: "Dream now" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("applies and undoes a memory pass from the dreaming panel", async () => {
        const baseJob = {
            proposedId: "a-1",
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 2,
            missingSessions: 0,
            estimate: {
                sessions: 2,
                sessionsFound: 2,
                messages: 8,
                trustedBytes: 12000,
                tokens: 4000,
                passes: 1,
                costLowUsd: null,
                costHighUsd: null,
            },
            dreamId: "d-9",
            state: "ready",
            holdReason: "",
            error: "",
            model: "claude-sonnet-5-5",
            inputTokens: 100,
            outputTokens: 20,
            costUsd: null,
            capsHit: [],
            ops: [{ op: "add", file: "notes.md", reason: "a standing preference", flags: [], applied: false }],
            checks: { approved: 1, refused: 0, unchecked: 0 },
            reason: null,
            canRun: false,
            canApply: true,
            canRevert: false,
        };
        const readyDreaming = { version: 1, planId: "1-2", updatedMs: 5, route: { via: "cli", model: "claude-sonnet-5-5", priced: false }, jobs: [baseJob] };
        const appliedDreaming = {
            ...readyDreaming,
            jobs: [
                {
                    ...baseJob,
                    state: "applied",
                    canApply: false,
                    canRevert: true,
                    ops: [{ ...baseJob.ops[0], applied: true }],
                },
            ],
        };
        const revertedDreaming = {
            ...readyDreaming,
            jobs: [{ ...baseJob, state: "reverted", canApply: false, canRevert: false, ops: [{ ...baseJob.ops[0], applied: false }] }],
        };
        status = { ok: true, inventory: INVENTORY, ready: READY, dreaming: readyDreaming };
        let action: { action?: string; proposedId?: string } | null = null;
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/dreams")
                ? { ok: true, planId: "1-2", dreaming: readyDreaming }
                : u.endsWith("/api/v1/move-in/dream/action")
                  ? ((action = JSON.parse(init?.body ?? "{}")), {
                        ok: true,
                        planId: "1-2",
                        dreaming: (action?.action === "apply" ? appliedDreaming : revertedDreaming),
                    })
                  : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        expect(container.textContent).toContain("1 changes proposed, 0 applied");
        fireEvent.click(getByRole("button", { name: "Apply pass" }));
        await settle();
        await settle();
        expect(action?.action).toBe("apply");
        expect(action?.proposedId).toBe("a-1");
        expect(container.textContent).toContain("1 changes proposed, 1 applied");
        fireEvent.click(getByRole("button", { name: "Undo pass" }));
        await settle();
        await settle();
        expect(action?.action).toBe("revert");
        expect(container.textContent).toContain("undone");
    });

    it("shows the changed files when applying a pass reports stale, and keeps the action available", async () => {
        const job = {
            proposedId: "a-1",
            domainId: "d-1",
            agentName: "Webby",
            agentId: "def-1",
            workspace: "/work/site",
            private: false,
            sessions: 2,
            missingSessions: 0,
            estimate: { sessions: 2, sessionsFound: 2, messages: 8, trustedBytes: 12000, tokens: 4000, passes: 1, costLowUsd: null, costHighUsd: null },
            dreamId: "d-9",
            state: "ready",
            holdReason: "",
            error: "",
            model: "claude-sonnet-5-5",
            inputTokens: 100,
            outputTokens: 20,
            costUsd: null,
            capsHit: [],
            ops: [{ op: "add", file: "notes.md", reason: "a standing preference", flags: [], applied: false }],
            checks: { approved: 1, refused: 0, unchecked: 0 },
            reason: null,
            canRun: false,
            canApply: true,
            canRevert: false,
        };
        const dreaming = { version: 1, planId: "1-2", updatedMs: 5, route: { via: "cli", model: "claude-sonnet-5-5", priced: false }, jobs: [job] };
        status = { ok: true, inventory: INVENTORY, ready: READY, dreaming };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/dreams")
                ? { ok: true, planId: "1-2", dreaming }
                : u.endsWith("/api/v1/move-in/dream/action")
                  ? { ok: false, error: "files changed since the pass read them: notes.md", stale: ["notes.md"] }
                  : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, container } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Apply pass" }));
        await settle();
        await settle();
        expect(container.textContent).toContain("files changed since the pass read them: notes.md");
        // Nothing was applied, so the same action is still offered for the retry.
        expect(getByRole("button", { name: "Apply pass" })).toBeTruthy();
    });

    it("offers to undo an import when no agent was made", async () => {
        const report = { planId: "1-2", imported: 2, skipped: 0, appended: 0, failed: [], withheld: [], bytes: 10 };
        const undone = { ok: true, planId: "1-2", ready: null, removed: [], workspaces: [], imported: 2, notes: [], undone: true };
        let sent: { keepAgents?: boolean } | null = null;
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/ingest")
                    ? { ok: true, planId: "1-2", report }
                    : u.endsWith("/api/v1/move-in/undo")
                      ? ((sent = JSON.parse(init?.body ?? "{}")), undone)
                      : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, queryByTestId } = render(() => <MoveInView ctx={ctx()} />);
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Run the dry run" }));
        await settle();
        await settle();
        expect(queryByTestId("move-in-undo")).toBeNull();
        fireEvent.click(getByRole("button", { name: "Import these sessions" }));
        await settle();
        await settle();
        fireEvent.click(getByRole("button", { name: "Undo this import" }));
        await settle();
        expect(queryByTestId("move-in-undo-confirm-keep")).toBeNull();
        fireEvent.click(getByRole("button", { name: "Remove the imported sessions" }));
        await settle();
        await settle();
        expect(sent?.keepAgents).toBe(false);
        expect(getByRole("button", { name: "Run the dry run" })).toBeTruthy();
    });

    it("says the sessions are still there after an undo that kept the agents, and can remove them", async () => {
        const created = { ok: true, planId: "1-2", ready: READY, created: [READY_AGENT], failed: [] };
        const undone = { ok: true, planId: "1-2", ready: { ...READY, undoneMs: 9 }, removed: [], workspaces: [], imported: 0, importsKept: 3, notes: [], undone: true };
        const sent: boolean[] = [];
        vi.stubGlobal("fetch", (url: string, init?: { body?: string }) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/team")
                    ? TEAM
                    : u.endsWith("/api/v1/move-in/create")
                      ? created
                      : u.endsWith("/api/v1/move-in/undo")
                        ? (sent.push(JSON.parse(init?.body ?? "{}").keepAgents), undone)
                        : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByTestId, getByText, queryByText } = render(() => <MoveInView ctx={ctx()} />);
        for (const name of ["Run the dry run", "Propose my team", "Create 1 agent", "Undo this move-in", "Undo but keep the agents"]) {
            await settle();
            await settle();
            fireEvent.click(getByRole("button", { name }));
        }
        await settle();
        await settle();
        expect(getByText(/3 imported sessions stay\./)).toBeTruthy();
        expect(queryByText(/and imported sessions\./)).toBeNull();
        fireEvent.click(getByTestId("move-in-remove-kept"));
        await settle();
        // Removing them deletes data, so the confirm is the destructive one.
        expect(getByRole("button", { name: "Remove the imported sessions" }).closest(".ui-confirm-panel--destructive")).not.toBeNull();
        fireEvent.click(getByRole("button", { name: "Remove the imported sessions" }));
        await settle();
        await settle();
        expect(sent).toEqual([true, false]);
    });

    it("says why an agent's tab was not opened", async () => {
        const note = "Webby's tab could not be opened: the window closed";
        const created = { ok: true, planId: "1-2", ready: READY, created: [READY_AGENT], failed: [], environmentNotes: [note] };
        vi.stubGlobal("fetch", (url: string) => {
            const u = String(url);
            const body = u.endsWith("/api/v1/move-in/stores")
                ? STORES
                : u.endsWith("/api/v1/move-in/inventory")
                  ? DRY_RUN
                  : u.endsWith("/api/v1/move-in/team")
                    ? TEAM
                    : u.endsWith("/api/v1/move-in/create")
                      ? created
                      : status;
            return Promise.resolve({ ok: true, json: () => Promise.resolve(body) });
        });
        const { getByRole, getByText } = render(() => <MoveInView ctx={ctx()} />);
        for (const name of ["Run the dry run", "Propose my team", "Create 1 agent"]) {
            await settle();
            await settle();
            fireEvent.click(getByRole("button", { name }));
        }
        await settle();
        await settle();
        expect(getByText(note)).toBeTruthy();
    });

    it("registers as a native pane tab with its label and icon", () => {
        expect(moveInPaneTab.view).toBe("move-in");
        expect(moveInPaneTab.label).toBe("Bring your history in");
        expect(moveInPaneTab.icon).toBe("truck-ramp-box");
        expect(moveInPaneTab.capabilities?.paneZoom).toEqual({});
        expect(moveInPaneTab.create).toBeTypeOf("function");
    });
});

describe("formatting", () => {
    it("reads bytes as a person does", () => {
        expect(formatBytes(0)).toBe("0 B");
        expect(formatBytes(999)).toBe("999 B");
        expect(formatBytes(1536)).toBe("1.5 KB");
        expect(formatBytes(4.4 * 1024 * 1024 * 1024)).toBe("4.4 GB");
    });

    it("reads a stamp as its day, and nothing as a dash", () => {
        expect(formatDay(null)).toBe("—");
        expect(formatDay(0)).toBe("1970-01-01");
        expect(formatDay(1_765_000_000_000)).toBe("2025-12-06");
    });
});
