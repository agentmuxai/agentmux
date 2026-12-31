// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Where each task sits on the Kanban, and in what order (docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md
// §6.3, §6.5; the stages: SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md §4). Pure: the section
// and its tests share it.

import { t as tr } from "@/app/i18n/i18n";
import { formatResetTime } from "@/app/store/agent-unavailable";
import type { AccountAvailability } from "@/types/rpc/AccountAvailability";

import { compareTasks, sortTie, type SortChoice } from "./kanban-sort";
import type { KanbanAfter, KanbanAgent, KanbanCardPr, KanbanTask } from "./kanban-types";

export type ColumnId = "backlog" | "research" | "specd" | "progress" | "needs" | "review" | "merged" | "released";

const COLUMN_IDS: readonly ColumnId[] = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];

export const COLUMNS: { id: ColumnId; label: string }[] = COLUMN_IDS.map((id) => ({
    id,
    get label() {
        return tr(`settings.kanban.source.${id}`);
    },
}));

/** The ids in `value` that are columns, once each, in column order: what a pane's `kanban:collapsed` meta
 *  holds, whatever was written there. */
export function parseCollapsed(value: unknown): ColumnId[] {
    if (!Array.isArray(value)) return [];
    return COLUMNS.map((c) => c.id).filter((id) => value.includes(id));
}

/** `collapsed` with `id` collapsed if it was open, open if it was collapsed. */
export function toggleCollapsed(collapsed: readonly ColumnId[], id: ColumnId): ColumnId[] {
    return parseCollapsed(collapsed.includes(id) ? collapsed.filter((c) => c !== id) : [...collapsed, id]);
}

/** What a collapsed column's strip says about it. */
export interface ColumnStats {
    count: number;
    /** Tasks put on hold. */
    held: number;
    /** How long the longest-unchanged task has sat there (ms); 0 for an empty column. */
    oldestMs: number;
}

/** The stats of a column's `tasks`, plus `extra` cards that are no task (agents working without one). */
export function columnStats(tasks: readonly KanbanTask[], now: number, extra = 0): ColumnStats {
    const oldest = tasks.reduce((min, t) => Math.min(min, t.updated_at), now);
    return {
        count: tasks.length + extra,
        held: tasks.filter((t) => t.state === "held").length,
        oldestMs: tasks.length ? Math.max(0, now - oldest) : 0,
    };
}

/** The columns that take a dropped card when collapsed, as they do open: the waiting ones. */
export function takesDrops(id: ColumnId): boolean {
    return id === "backlog" || id === "specd";
}

/** The Kanban section's width at or under which the board is one list (§8 of the stages spec); `kanban.scss`'s
 *  `$kanban-narrow` is the same number. */
export const KANBAN_NARROW_PX = 760;

/** The kinds of task that write a document for the operator to approve: a build that starts after one
 *  of them is Spec'd once it is accepted. Matched case-insensitively. */
const RESEARCH_KINDS = new Set(["spec", "research"]);

export function isResearchKind(kind: string | undefined): boolean {
    return !!kind && RESEARCH_KINDS.has(kind.trim().toLowerCase());
}

/** The columns a finished task sits in. */
export function isFinishedColumn(c: ColumnId): boolean {
    return c === "merged" || c === "released";
}

/** Approved and not started: a waiting task whose every predecessor is finished, at least one of them a
 *  spec or research task that was accepted (done), not cancelled. */
export function isSpecd(t: KanbanTask): boolean {
    const after = t.card.after ?? [];
    const research = after.filter((a) => isResearchKind(a.kind));
    return (
        research.length > 0 &&
        after.every((a) => a.state === "done" || a.state === "cancelled") &&
        research.some((a) => a.state === "done")
    );
}

/** A word for what a task is: "spec", "research" or "build" (any other kind, or none). */
export function stageWord(t: KanbanTask): string {
    if (!isResearchKind(t.kind)) return tr("kanban.word.build");
    return tr(t.kind.trim().toLowerCase() === "spec" ? "kanban.word.spec" : "kanban.word.research");
}

/** "out of quota until Sun 7 PM", or "out of quota" when the provider named no time. */
export function quotaReason(resetsAtMs: number | null | undefined, now: number = Date.now()): string {
    return resetsAtMs ? tr("kanban.reason.quotaUntil", { time: formatResetTime(resetsAtMs, now) }) : tr("kanbanBoard.agentState.limited");
}

/** Why a task needs the operator, or null when it doesn't. The first line of its card in Needs you. */
export function needsReason(t: KanbanTask, now: number = Date.now()): string | null {
    switch (t.state) {
        case "blocked":
            return t.card.question ? tr("kanban.reason.asks", { question: t.card.question }) : tr("kanban.reason.asksSomething");
        case "failed":
            return tr("kanban.reason.failed", { count: t.attempts });
        case "claimed": {
            const h = t.holder;
            if (!h || h.state === "gone") return tr("kanban.reason.closed");
            if (h.state === "waiting") return tr("kanban.reason.waiting");
            if (h.state === "limited") return quotaReason(t.holder_unavailable?.resets_at_ms, now);
            if (h.state === "signed_out") return tr("kanban.reason.signIn");
            if (h.state === "error") return tr("kanban.reason.errored");
            if (h.state === "stopped") return tr("kanban.reason.stopped");
            return null;
        }
        default:
            return null;
    }
}

/** `owner/name` as GitHub names one. A trailing `.git` is not part of the name. */
const OWNER_NAME = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

/** Whether a card's pull request link names a repository other than the task's. A github.com address is
 *  that repository. A card that names no GitHub repository takes any pull request as its own. srv's
 *  `linked_elsewhere` does the same. */
function linksOtherRepo(card: KanbanTask["card"]): boolean {
    const m = /github\.com\/([^/]+\/[^/?#]+)\/pulls?\/|^\s*([^/\s]+\/[^/#\s]+)#/.exec(card.pr_url);
    const linked = withoutGit(m?.[1] ?? m?.[2] ?? "").toLowerCase();
    const own = githubRepo(card.repo);
    return linked.length > 0 && !!own && linked !== own;
}

/** `owner/name` from what a card stores. A github.com address (with or without a scheme, and `www.`) is
 *  that repository. `local:<folder>`, `host/group/project` and another host are not. The same rule as
 *  srv's `owner_and_repo`. */
function githubRepo(repo: string): string | null {
    const raw = repo.trim();
    const onGithub = githubComPath(raw);
    if (onGithub !== null) {
        const [owner, name] = onGithub.split(/[/?#]/).filter((part) => part.length > 0);
        return owner && name ? ownerName(owner, name) : null;
    }
    const slash = raw.indexOf("/");
    if (slash <= 0 || raw.indexOf("/", slash + 1) !== -1) return null;
    return ownerName(raw.slice(0, slash), raw.slice(slash + 1));
}

/** The path after `github.com/` when `raw` names that host, or null. */
function githubComPath(raw: string): string | null {
    const rest = raw.replace(/^https?:\/\//i, "");
    const found = /^(?:www\.)?github\.com\/(.*)$/i.exec(rest);
    return found ? found[1] : null;
}

function ownerName(owner: string, name: string): string | null {
    const bare = `${owner}/${withoutGit(name)}`;
    return bare.length > 1 && OWNER_NAME.test(bare) ? bare.toLowerCase() : null;
}

function withoutGit(name: string): string {
    let bare = name;
    while (bare.endsWith(".git")) bare = bare.slice(0, -4);
    return bare;
}

/** A stored id for a caller who had none. The same mark srv writes. */
const NO_AGENT = "-";

/** Whether this pull request is in the repository the card names. A card that names none is not its own:
 *  the linker and the other linked pull requests still decide. */
function ofTheTasksRepo(cardRepo: string, prRepo: string): boolean {
    const card = githubRepo(cardRepo);
    const pr = githubRepo(prRepo);
    return !!card && !!pr && card === pr;
}

/** An id matches the agent who handed the task in. A row with no id still counts for a holder or a hand-in.
 *  No token on both sides counts. A hand-in with no token also matches a row whose id is that agent's name. */
function linkedByHandIn(source: string, linkedBy: string | undefined, uid: string, name: string): boolean {
    const id = linkedBy ?? "";
    if (id === "") return source === "holder" || source === "hand_in";
    if (id === uid && uid !== "" && uid !== NO_AGENT) return true;
    const noToken = uid === "" || uid === NO_AGENT;
    if (id === NO_AGENT && noToken) return true;
    return uid === "" && id.toLowerCase() === name.toLowerCase();
}

/** Another linked pull request is still open, or was closed without merging. */
function unfinishedSibling(prs: readonly KanbanCardPr[], merged: KanbanCardPr): boolean {
    return prs.some(
        (p) =>
            !p.unlinked &&
            (p.state === "open" || p.state === "closed") &&
            !(p.number === merged.number && p.repo.toLowerCase() === merged.repo.toLowerCase()),
    );
}

/** Why a task stays in Review after a pull request merged, or null when that merge counts. The task's own
 *  repository counts. A card that names none does not, and neither does another repository, unless the agent
 *  who handed the task in linked it and no other linked pull request is unfinished. */
export function stayReason(t: KanbanTask): string | null {
    if (t.state !== "review") return null;
    const prs = t.card.prs ?? [];
    // The task's own pull request is still open: its merge accepts the task, so there is nothing to ask of anyone.
    if (prs.some((p) => !p.unlinked && p.state === "open" && ofTheTasksRepo(t.card.repo, p.repo))) return null;
    const others = prs.filter((p) => !p.unlinked && p.state === "merged" && !ofTheTasksRepo(t.card.repo, p.repo));
    const counts = others.some(
        (p) => linkedByHandIn(p.source, p.linked_by, t.claimed_by_uid, t.claimed_by) && !unfinishedSibling(prs, p),
    );
    if (others.length === 0 || counts) return null;
    return t.card.repo.trim() ? tr("kanban.reason.otherRepo") : tr("kanban.reason.noRepo");
}

/** The release that has the task's own work: none while a task that is not finished is linked to another
 *  repository's pull request, whose release is not the task's. */
export function releaseOf(t: KanbanTask): string {
    const finished = t.state === "done" || t.state === "cancelled";
    return !finished && linksOtherRepo(t.card) ? "" : (t.card.pr?.released_in ?? "");
}

/** Where a task's work in hand is: Merged once the pull request its link names merged, Review while it waits, else
 *  research or progress. A merged pull request of another repository is something the work needed, so it counts as
 *  neither. srv's `pr_stage` does the same. */
function workingColumn(t: KanbanTask): ColumnId {
    const inProgress: ColumnId = isResearchKind(t.kind) ? "research" : "progress";
    if (t.card.pr?.merged_at) return linksOtherRepo(t.card) ? inProgress : "merged";
    return t.card.pr_url ? "review" : inProgress;
}

/** The column a task belongs in: its stored state, its kind and what it starts after, its PR, and its
 *  holder's live state. Review is the PR's review (muxreview), not the operator's: a held task with a PR
 *  link sits there until the PR merges. A cancelled task sits under Merged, folded away. */
export function columnOf(t: KanbanTask): ColumnId {
    switch (t.state) {
        case "open":
        case "held":
            return isSpecd(t) ? "specd" : "backlog";
        case "review":
            return "review";
        case "done":
            return t.card.pr?.released_in ? "released" : "merged";
        case "cancelled":
            return "merged";
        case "blocked":
        case "failed":
            return "needs";
        case "claimed":
            return needsReason(t) ? "needs" : workingColumn(t);
        default:
            return "backlog";
    }
}

/** An account episode as far as the count is concerned: the agents it covers, by definition id and by pane. */
type CoveringEpisode = Pick<AccountAvailability, "agent_ids" | "block_ids">;

/** Whether a task is in Needs you only because its holder is out of quota or signed out. */
function isUnavailableHolder(t: KanbanTask): boolean {
    return t.state === "claimed" && (t.holder?.state === "limited" || t.holder?.state === "signed_out");
}

/** Whether an open account episode already covers this task's holder: the episode is one item for all its
 *  agents (SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md §6.2), so its tasks aren't counted again. */
function coveredByEpisode(t: KanbanTask, episodes: readonly CoveringEpisode[]): boolean {
    const block = t.holder?.block_id;
    const uids = [t.claimed_by_uid, t.holder?.uid].filter((u): u is string => !!u);
    return episodes.some((e) => (!!block && e.block_ids.includes(block)) || uids.some((u) => e.agent_ids.includes(u)));
}

/** How many tasks need the operator: the Swarm's title count on the Kanban and the widget-bar badge's. A task whose
 *  holder is out of quota or signed out still sits in Needs you with its reason, but is counted only when no
 *  open account episode covers that holder (e.g. no run account could be resolved); the episodes are counted
 *  once each by the caller. */
export function needsCountOf(tasks: KanbanTask[], episodes: readonly CoveringEpisode[] = []): number {
    return tasks.filter((t) => countsAsNeed(t, episodes)).length;
}

/** Whether a task is one of those {@link needsCountOf} counts: the one rule for the number and for a list of them. */
export function countsAsNeed(t: KanbanTask, episodes: readonly CoveringEpisode[] = []): boolean {
    return columnOf(t) === "needs" && !(isUnavailableHolder(t) && coveredByEpisode(t, episodes));
}

/** A waiting task's place in its backlog: the operator's rank, else when it was filed (srv's claim order). */
export function rankOf(t: KanbanTask): number {
    return t.card.rank ?? t.created_at;
}

/** srv's claim order within one agent's backlog: priority, then rank. */
export function backlogOrder(a: KanbanTask, b: KanbanTask): number {
    return b.priority - a.priority || rankOf(a) - rankOf(b);
}

/** A rank that puts a task between two others (either end may be missing). */
export function rankBetween(before: number | undefined, after: number | undefined): number {
    if (before === undefined && after === undefined) return Date.now();
    if (before === undefined) return (after as number) - 1000;
    if (after === undefined) return before + 1000;
    return (before + after) / 2;
}

export interface BacklogGroup {
    /** Which list this is. Stable when the board refreshes. Two agents can share a slug. */
    id: string;
    /** The agent's slug, or "" for Anyone. A drop stores this when the list has no `uid`. */
    key: string;
    /** The agent's id. A drop stores this when the list has one. Empty when it has none. */
    uid: string;
    /** `target_agent_name` when a task has it, else the slug. Anyone uses the Anyone word. */
    label: string;
    agent: KanbanAgent | undefined;
    tasks: KanbanTask[];
}

/** One agent, and not when the task carries an id and that agent has another. Two agents with the same
 *  name stay unmatched. */
function acceptSlug(uid: string | undefined, found: readonly KanbanAgent[]): KanbanAgent | undefined {
    if (found.length !== 1) return undefined;
    const match = found[0];
    if (uid && match.uid && match.uid !== uid) return undefined;
    return match;
}

/** A running agent this task names. The roster lists only agents that are running. Its id wins, then an
 *  exact slug, then a slug that matches with case aside when that slug is one agent. A display name never
 *  matches: a drop stores a slug, and that is what a claim compares. */
function agentForBacklog(t: KanbanTask, agents: readonly KanbanAgent[]): KanbanAgent | undefined {
    const written = t.target_agent;
    if (!written) return undefined;
    const uid = t.target_agent_uid;
    if (uid) {
        const byUid = agents.find((a) => !!a.uid && a.uid === uid);
        if (byUid) return byUid;
    }
    const exact = agents.filter((a) => a.name === written);
    if (exact.length > 0) return acceptSlug(uid, exact);
    return acceptSlug(
        uid,
        agents.filter((a) => a.name.toLowerCase() === written.toLowerCase())
    );
}

interface WaitingBucket {
    agent: KanbanAgent | undefined;
    tasks: KanbanTask[];
}

/** Tasks for one stopped agent. Same id, or the same slug with case aside when that does not join two ids. */
function stoppedBuckets(tasks: readonly KanbanTask[]): WaitingBucket[] {
    const byUid = new Map<string, WaitingBucket>();
    const loose: KanbanTask[] = [];
    for (const t of tasks) {
        const uid = t.target_agent_uid;
        if (!uid) {
            loose.push(t);
            continue;
        }
        let bucket = byUid.get(uid);
        if (!bucket) {
            bucket = { agent: undefined, tasks: [] };
            byUid.set(uid, bucket);
        }
        bucket.tasks.push(t);
    }
    const byFold = new Map<string, WaitingBucket>();
    for (const t of loose) {
        const fold = t.target_agent.toLowerCase();
        const hits = [...byUid.values()].filter((b) => b.tasks.some((x) => x.target_agent.toLowerCase() === fold));
        if (hits.length === 1) {
            hits[0].tasks.push(t);
            continue;
        }
        let bucket = byFold.get(fold);
        if (!bucket) {
            bucket = { agent: undefined, tasks: [] };
            byFold.set(fold, bucket);
        }
        bucket.tasks.push(t);
    }
    return [...byUid.values(), ...byFold.values()];
}

/** One spelling a task wrote. Prefer one that is not all lower-case, then locale order. A claim compares
 *  the slug as stored, so this never invents a lower-case spelling. */
function writtenSpelling(spellings: Iterable<string>): string {
    const list = [...new Set(spellings)].filter((s) => s);
    const mixed = list.filter((s) => s !== s.toLowerCase());
    const pool = (mixed.length > 0 ? mixed : list).sort((a, b) => a.localeCompare(b));
    return pool[0] ?? "";
}

/** The slug a drop stores. A task that carries an id wrote the spelling a claim compares. */
function dropKey(tasks: readonly KanbanTask[]): string {
    const withUid: string[] = [];
    const any: string[] = [];
    for (const t of tasks) {
        if (!t.target_agent) continue;
        any.push(t.target_agent);
        if (t.target_agent_uid) withUid.push(t.target_agent);
    }
    return writtenSpelling(withUid.length > 0 ? withUid : any);
}

/** The id a drop stores: the running agent's, else the smallest id on its tasks. */
function bucketUid(agent: KanbanAgent | undefined, tasks: readonly KanbanTask[]): string {
    if (agent?.uid) return agent.uid;
    let best = "";
    for (const t of tasks) {
        const uid = t.target_agent_uid;
        if (uid && (!best || uid.localeCompare(best) < 0)) best = uid;
    }
    return best;
}

/** Which list the board mounts. Built from `uid`, never read back out of this string. */
function listId(uid: string, key: string): string {
    if (key === "") return "";
    return uid ? `uid:${uid}` : `slug:${key}`;
}

/** `target_agent_name` when a task has it, else the slug. One name either way the tasks are ordered. */
function groupLabel(tasks: readonly KanbanTask[], key: string): string {
    const names = new Set<string>();
    for (const t of tasks) {
        if (t.target_agent_name) names.add(t.target_agent_name);
    }
    if (names.size === 0) return key;
    return [...names].sort((a, b) => a.localeCompare(b))[0];
}

function orderedTasks(list: readonly KanbanTask[], sort: SortChoice | null): KanbanTask[] {
    if (!sort) return [...list].sort(backlogOrder);
    if (sort.key === "agent") return [...list].sort(sortTie);
    return [...list].sort((a, b) => compareTasks(a, b, sort));
}

/** The list's own id, so two lists with one slug stay in the same order either way the tasks arrive. */
function groupUid(g: BacklogGroup): string {
    return g.uid;
}

function bySlug(a: BacklogGroup, b: BacklogGroup): number {
    if (a.key === "") return b.key === "" ? 0 : 1;
    if (b.key === "") return -1;
    return a.key.localeCompare(b.key) || groupUid(a).localeCompare(groupUid(b));
}

/** A waiting column (Backlog, or Spec'd, or a stage showing both) grouped by who each task waits for: one
 *  group per agent, alphabetically, then Anyone. The same agent written two ways ("demo-ada" on the task,
 *  "Demo-Ada" from a drop) is one list, including when that agent is stopped. With a sort
 *  (SPEC_KANBAN_SECTION_SORT_2026_12_20.md D7) the tasks inside a group follow it; the Agent key orders
 *  the groups themselves, Anyone last. */
export function backlogGroups(
    tasks: KanbanTask[],
    agents: KanbanAgent[],
    column: ColumnId | readonly ColumnId[] = "backlog",
    sort: SortChoice | null = null
): BacklogGroup[] {
    const columns: readonly ColumnId[] = typeof column === "string" ? [column] : column;
    const anyone: KanbanTask[] = [];
    const byAgent = new Map<string, WaitingBucket>();
    const stopped: KanbanTask[] = [];
    for (const t of tasks) {
        if (!columns.includes(columnOf(t))) continue;
        if (!t.target_agent) {
            anyone.push(t);
            continue;
        }
        const matched = agentForBacklog(t, agents);
        if (!matched) {
            stopped.push(t);
            continue;
        }
        let bucket = byAgent.get(matched.uid || matched.name);
        if (!bucket) {
            bucket = { agent: matched, tasks: [] };
            byAgent.set(matched.uid || matched.name, bucket);
        }
        bucket.tasks.push(t);
    }
    const buckets = [...byAgent.values(), ...stoppedBuckets(stopped)];
    const out: BacklogGroup[] = buckets.map((bucket) => {
        const key = bucket.agent ? bucket.agent.name : dropKey(bucket.tasks);
        const uid = bucketUid(bucket.agent, bucket.tasks);
        return {
            id: listId(uid, key),
            key,
            uid,
            label: groupLabel(bucket.tasks, key),
            agent: bucket.agent,
            tasks: orderedTasks(bucket.tasks, sort),
        };
    });
    if (anyone.length) {
        out.push({
            id: "",
            key: "",
            uid: "",
            label: tr("kanban.drawer.anyone"),
            agent: undefined,
            tasks: orderedTasks(anyone, sort),
        });
    }
    if (sort?.key === "agent") {
        const dir = sort.dir === "asc" ? 1 : -1;
        // Agent sort follows the chip: a running agent's display, else this list's heading.
        const shown = (g: BacklogGroup) => (g.agent?.display || g.label).toLowerCase();
        return out.sort((a, b) => {
            if (a.key === "") return b.key === "" ? 0 : 1;
            if (b.key === "") return -1;
            return dir * shown(a).localeCompare(shown(b)) || bySlug(a, b);
        });
    }
    // Order by the slug. The heading must not reshuffle the lists.
    return out.sort(bySlug);
}

/** Tasks of one column, in the order the column shows them. */
export function columnTasks(tasks: KanbanTask[], column: ColumnId): KanbanTask[] {
    const list = tasks.filter((t) => columnOf(t) === column);
    if (column === "backlog" || column === "specd") return list.sort(backlogOrder);
    // Newest change first everywhere else: what just moved is on top.
    return list.sort((a, b) => b.updated_at - a.updated_at);
}

/** Agents at work with no task on the board: shown as untracked cards (§6.6). */
export function untrackedAgents(agents: KanbanAgent[], tasks: KanbanTask[]): KanbanAgent[] {
    const holding = new Set(
        tasks
            .filter((t) => t.state === "claimed" || t.state === "blocked")
            .flatMap((t) => [t.claimed_by_uid, t.claimed_by].filter((x) => x))
    );
    return agents.filter(
        (a) => (a.state === "working" || a.state === "waiting") && !holding.has(a.uid ?? "") && !holding.has(a.name)
    );
}

/** What the Review column header says: how many, how many of them are specs, and how long the oldest
 *  has waited. */
export function reviewLoad(tasks: KanbanTask[], now: number): { count: number; specs: number; oldestMs: number } {
    const inReview = tasks.filter((t) => columnOf(t) === "review");
    const oldest = inReview.reduce((min, t) => Math.min(min, t.updated_at), now);
    return {
        count: inReview.length,
        specs: inReview.filter((t) => isResearchKind(t.kind)).length,
        oldestMs: inReview.length ? now - oldest : 0,
    };
}

/** An agent's name as a person reads it: "Tess", not its id "tess-2". */
export function agentLabel(a: Pick<KanbanAgent, "name" | "display">): string {
    return a.display || a.name;
}

/** Who a task's card names as its owner, as a person reads it: the holder, else the agent it is for. */
export function ownerLabel(t: KanbanTask): string {
    return t.claimed_by ? t.claimed_by_name || t.claimed_by : t.target_agent_name || t.target_agent;
}

/** Who asked for a task, in words. */
export function askedByYou(t: KanbanTask): boolean {
    return t.card.requested_by_kind === "operator" && !t.card.filed_by;
}

export function requestedBy(t: KanbanTask): string {
    const c = t.card;
    if (c.requested_by_kind === "operator") return c.filed_by ? tr("kanban.who.youVia", { who: c.filed_by }) : tr("kanban.who.you");
    if (c.requested_by_kind === "agent" && c.requested_by) return c.requested_by;
    return c.filed_by || t.created_by || tr("kanban.who.unknown");
}

/** The checklist's progress, "3/7", or null without one. */
export function checklistProgress(t: KanbanTask): string | null {
    const list = t.card.checklist ?? [];
    if (!list.length) return null;
    return `${list.filter((i) => i.status === "completed").length}/${list.length}`;
}

interface RepoLane {
    /** The repository, `""` for tasks with none. */
    repo: string;
    label: string;
    tasks: KanbanTask[];
}

/** A repository's name as a lane or card shows it: `owner/repo`, or a local folder's last part. */
export function repoLabel(repo: string): string {
    if (!repo) return tr("kanban.noRepository");
    return repo.startsWith("local:") ? repo.replace(/^local:.*[\\/]/, "") : repo;
}

/** The board split into one lane per repository (§6.11), those with unfinished work first, each by name;
 *  tasks with no repository last. */
export function repoLanes(tasks: KanbanTask[]): RepoLane[] {
    const byRepo = new Map<string, KanbanTask[]>();
    for (const t of tasks) {
        const list = byRepo.get(t.card.repo) ?? [];
        list.push(t);
        byRepo.set(t.card.repo, list);
    }
    const active = (l: KanbanTask[]) => l.some((t) => !isFinishedColumn(columnOf(t)));
    return [...byRepo.entries()]
        .map(([repo, list]) => ({ repo, label: repoLabel(repo), tasks: list }))
        .sort((a, b) => {
            if (!a.repo !== !b.repo) return a.repo ? -1 : 1;
            if (active(a.tasks) !== active(b.tasks)) return active(a.tasks) ? -1 : 1;
            return a.label.localeCompare(b.label);
        });
}

/** Review's soft limit from the settings (`kanban:reviewlimit`, D6): a positive whole number, else none (0). */
export function reviewLimitOf(settings: Record<string, unknown> | undefined): number {
    const v = settings?.["kanban:reviewlimit"];
    return typeof v === "number" && Number.isFinite(v) && v > 0 ? Math.floor(v) : 0;
}

/** A section heading's default size, in px, in the list view (the narrow pane): the tinted head marks the section. */
const KANBAN_HEADING_SIZE_DEFAULT = 12;
export const KANBAN_HEADING_SIZE_MIN = 12;
export const KANBAN_HEADING_SIZE_MAX = 32;

/** The size of a section's heading in the list view from the settings (`kanban:headingsize`), in px: a whole number from 12 to 32, else the default. */
export function headingSizeOf(settings: Record<string, unknown> | undefined): number {
    const v = settings?.["kanban:headingsize"];
    if (typeof v !== "number" || !Number.isFinite(v)) return KANBAN_HEADING_SIZE_DEFAULT;
    return Math.min(KANBAN_HEADING_SIZE_MAX, Math.max(KANBAN_HEADING_SIZE_MIN, Math.round(v)));
}

/** The tasks this one starts after that aren't finished yet: while any is, nobody takes it. */
export function waitingOn(t: KanbanTask): KanbanAfter[] {
    return (t.card.after ?? []).filter((a) => a.state !== "done" && a.state !== "cancelled");
}

/** "#12, 15" → ["12", "15"]: the numbers typed for "starts after". */
export function parseAfter(text: string): string[] {
    return text
        .split(/[\s,;]+/)
        .map((s) => s.replace(/^#/, ""))
        .filter(Boolean);
}

/** A PR link's label: "#12" for a GitHub PR address, else "PR". */
export function prLabel(url: string): string {
    const m = /\/pull\/(\d+)/.exec(url);
    return m ? `#${m[1]}` : "PR";
}

/** The pull requests a card lists, those taken off it left out. */
const listed = (card: KanbanTask["card"]) => (card.prs ?? []).filter((p) => !p.unlinked);

/** Whether a card's pull request is named by `q`: its number (`12`, `#12`) or `owner/repo#12`. */
function matchesPr(card: KanbanTask["card"], q: string): boolean {
    const s = q.trim().toLowerCase().replace(/^#/, "");
    return !!s && listed(card).some((p) => String(p.number) === s || `${p.repo}#${p.number}`.toLowerCase() === s);
}

/** The values of the "waits on" filter: nothing (anyone), any open pull request, or who the blocked one waits on. */
export const WAITS_FILTERS = ["", "open", "author", "reviewer", "ci", "queue", "person"] as const;

/** Whether a card passes the "waits on" filter: any open pull request that waits on `wait`, or (`open`) any open one. */
export function matchesWaits(card: KanbanTask["card"], wait: string): boolean {
    if (!wait) return true;
    const open = listed(card).filter((p) => p.state === "open");
    return wait === "open" ? open.length > 0 : open.some((p) => p.waits_on === wait);
}

/** Whether a task matches the search box: title, number, agent, repository, branch, or one of its pull requests'
 *  numbers (`12`, `#12`, `owner/repo#12`). */
export function matchesQuery(t: KanbanTask, q: string): boolean {
    const s = q.trim().toLowerCase();
    if (!s) return true;
    if (s.replace(/^#/, "") === String(t.card.num)) return true;
    if (matchesPr(t.card, s)) return true;
    return [t.title, t.target_agent, t.claimed_by, t.card.repo, t.card.branch, t.kind]
        .filter(Boolean)
        .some((f) => f.toLowerCase().includes(s));
}
