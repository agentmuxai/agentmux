// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { phraseCommand } from "@/app/agent-model/command-phrase";
import { t } from "@/app/i18n/i18n";

/**
 * What a running tool call is doing, in words, for the working row's live
 * status. Prefers the words the model already wrote for exactly this: Bash's
 * `description`, the Agent tool's `description`. Otherwise a plain verb and
 * the object (a file's base name, a search pattern). Never `Tool · arg`.
 *
 * docs/specs/SPEC_AGENT_TURN_MODEL_AND_LIVE_STATUS_2026_10_08.md §6.2.
 */

/** Tools grouped by what they do, so a burst of one kind folds into one line. */
export type ToolFamily = "read" | "search" | "edit" | "bash" | "agent" | "web" | "plan" | "other";

export interface ToolActivity {
    family: ToolFamily;
    /** One call, alone: "Running the srv test suite", "Reading AgentFooter.tsx". */
    label: string;
}

/** A call's activity with its words read when shown, so a call held in the pane's state follows the app's language. */
function activityOf(family: ToolFamily, words: () => string): ToolActivity {
    return {
        family,
        get label() {
            return words();
        },
    };
}

const MAX_LABEL = 80;

function clip(s: string, max = MAX_LABEL): string {
    const one = s.replace(/\s+/g, " ").trim();
    return one.length > max ? `${one.slice(0, max - 1)}…` : one;
}

function basename(path: string): string {
    const parts = path.split(/[\\/]/).filter(Boolean);
    return parts.at(-1) ?? path;
}

function str(v: unknown): string | null {
    return typeof v === "string" && v.trim() ? v.trim() : null;
}

/** "Run the tests" → "Running the tests"; anything else is kept as written. */
function asProgressive(description: string): string {
    const m = /^(\w+)(\b[\s\S]*)$/.exec(description);
    if (!m) return description;
    const [, verb, rest] = m;
    const lower = verb.toLowerCase();
    // Already "-ing", or not a plain imperative verb we can safely inflect.
    if (lower.endsWith("ing") || !/^[a-z]+$/.test(lower) || lower.length < 3) return description;
    const IRREGULAR: Record<string, string> = { run: "Running", get: "Getting", set: "Setting", stop: "Stopping", put: "Putting", cut: "Cutting", see: "Seeing", be: "Being" };
    let ing = IRREGULAR[lower];
    if (!ing) {
        const stem = lower.endsWith("ie") ? `${lower.slice(0, -2)}y` : lower.endsWith("e") && !lower.endsWith("ee") ? lower.slice(0, -1) : lower;
        ing = `${stem[0].toUpperCase()}${stem.slice(1)}ing`;
    }
    return `${ing}${rest}`;
}

/** The working row's words for one tool call. */
export function toolActivity(name: string, params: Record<string, unknown> | undefined): ToolActivity {
    const p = params ?? {};
    const short = name.startsWith("mcp__") ? (name.split("__").at(-1) ?? name) : name;
    switch (name) {
        case "Bash":
        case "BashOutput":
        case "PowerShell": {
            const description = str(p.description);
            if (description) return { family: "bash", label: clip(asProgressive(description)) };
            const command = str(p.command);
            return activityOf("bash", () => (command ? clip(asProgressive(phraseCommand(command))) : t("toolActivity.runningCommand")));
        }
        case "Agent":
        case "Task":
            return subagentActivity(str(p.description), str(p.subagent_type));
        case "Read":
        case "NotebookRead": {
            const path = str(p.file_path) ?? str(p.notebook_path) ?? str(p.path);
            return activityOf("read", () => (path ? t("toolActivity.reading", { name: clip(basename(path), 60) }) : t("toolActivity.readingFile")));
        }
        case "Grep":
        case "Glob": {
            const pattern = str(p.pattern);
            return activityOf("search", () => (pattern ? t("toolActivity.searchingFor", { pattern: clip(pattern, 50) }) : t("toolActivity.searchingCode")));
        }
        case "Edit":
        case "MultiEdit":
        case "NotebookEdit": {
            const path = str(p.file_path) ?? str(p.notebook_path);
            return activityOf("edit", () => (path ? t("toolActivity.editing", { name: clip(basename(path), 60) }) : t("toolActivity.editingFile")));
        }
        case "Write": {
            const path = str(p.file_path);
            return activityOf("edit", () => (path ? t("toolActivity.writing", { name: clip(basename(path), 60) }) : t("toolActivity.writingFile")));
        }
        case "WebSearch": {
            const query = str(p.query);
            return activityOf("web", () => (query ? t("toolActivity.searchingWebFor", { query: clip(query, 60) }) : t("toolActivity.searchingWeb")));
        }
        case "WebFetch": {
            const host = hostOf(str(p.url));
            return activityOf("web", () => (host ? t("toolActivity.reading", { name: host }) : t("toolActivity.fetchingPage")));
        }
        case "TodoWrite":
            return activityOf("plan", () => t("toolActivity.updatingPlan"));
        default:
            return activityOf("other", () => t("toolActivity.using", { name: clip(short, 40) }));
    }
}

/** A subagent call: its kind and what it was asked to do. */
function subagentActivity(description: string | null, kind: string | null): ToolActivity {
    return activityOf("agent", () => {
        const who = kind && kind !== "general-purpose" ? t("toolActivity.kindAgent", { kind }) : t("toolActivity.subagent");
        return description ? clip(`${who}: ${description}`) : t("toolActivity.working", { who });
    });
}

function hostOf(url: string | null): string | null {
    try {
        return url ? new URL(url).host : null;
    } catch {
        return null;
    }
}

/** The most a status bar readout keeps of a call's words: one line beside the agent's name and the time. */
export const TOOL_WHAT_MAX = 40;

/**
 * A tool call in one short readout's worth of words, for the status bar's "last sound" line: the description the
 * harness wrote for the call when it gives one, else what the call is ("Reading a.ts", "Using SendMessage"), and
 * for a harness that sends only a title with the command in it ("Execute `Set-Location …; git diff …`"), the
 * title's first word. Never the whole command line.
 */
export function toolWhat(name: string, params: Record<string, unknown> | undefined): string {
    const p = params ?? {};
    const description = str(p.description);
    if (description) return clip(asProgressive(description), TOOL_WHAT_MAX);
    const activity = toolActivity(name, p);
    if (activity.family !== "other") return clip(activity.label, TOOL_WHAT_MAX);
    const title = name.replace(/\s+/g, " ").trim();
    if (!title) return t("toolActivity.aTool");
    // A name ("SendMessage") or a short title ("Run tests") reads as it is; a title carrying a command line does not.
    if (title.startsWith("mcp__")) return clip(title.split("__").at(-1) ?? title, TOOL_WHAT_MAX);
    if (title.includes("`") || title.length > TOOL_WHAT_MAX) return clip(title.split(" ")[0], 24);
    return clip(title, TOOL_WHAT_MAX);
}

/**
 * The same call's words whole, for the readout's tooltip: the description the harness wrote, in full, or its title
 * (the command line, for a harness that sends one). The readout shows `toolWhat`; this is what that had to cut.
 */
export function toolWhatFull(name: string, params: Record<string, unknown> | undefined): string {
    const p = params ?? {};
    const description = str(p.description);
    if (description) return asProgressive(description).replace(/\s+/g, " ").trim();
    const title = name.replace(/\s+/g, " ").trim();
    if (!title) return t("toolActivity.aTool");
    const activity = toolActivity(name, p);
    // A tool this build knows is already its whole short words ("Reading a.ts"); a title may carry more than the readout.
    return activity.family !== "other" ? activity.label : title;
}

const FAMILY_PLURAL: Partial<Record<ToolFamily, (count: number) => string>> = {
    read: (count) => t("toolActivity.files", { count }),
    search: (count) => t("toolActivity.searches", { count }),
    edit: (count) => t("toolActivity.edits", { count }),
    bash: (count) => t("toolActivity.commands", { count }),
    agent: (count) => t("toolActivity.subagents", { count }),
    web: (count) => t("toolActivity.lookups", { count }),
};

/** Several calls running at once, in one line: the single call's own label,
 *  "Reading 3 files" for one kind, or "3 tools running" for a mix. */
export function foldActivities(activities: readonly ToolActivity[]): string | null {
    if (activities.length === 0) return null;
    if (activities.length === 1) return activities[0].label;
    const families = new Set(activities.map((a) => a.family));
    if (families.size === 1) {
        const plural = FAMILY_PLURAL[activities[0].family];
        if (plural) return plural(activities.length);
    }
    // A subagent among them is the one worth naming.
    const agent = activities.find((a) => a.family === "agent");
    if (agent) return `${agent.label} (+${activities.length - 1})`;
    return t("toolActivity.tools", { count: activities.length });
}
