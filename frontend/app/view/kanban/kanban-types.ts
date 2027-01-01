// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban's data as srv's `kanban.*` commands send it
// (crates/srv/src/server/app_api/kanban.rs, docs/specs/SPEC_WARDEN_KANBAN_2026_10_20.md §7).

import type { KanbanStageSet } from "./kanban-stages";

/** A task's state in the queue (`work_state` in crates/srv-core/src/backend/storage/work_queue.rs). */
export type TaskState = "open" | "held" | "claimed" | "blocked" | "review" | "done" | "failed" | "cancelled";

/** An agent's state as srv decides it (`AgentState`), or `gone` when it isn't registered. */
export type KanbanAgentState = "working" | "waiting" | "idle" | "stopped" | "error" | "limited" | "signed_out" | "gone";

/** Why a task's holder can't work (`Unavailable` in crates/srv-core/src/backend/agent_state.rs): out of quota, or
 *  signed out. Absent from an older srv, and while the holder can work. */
export interface KanbanUnavailable {
    state: "limited" | "signed_out";
    title: string;
    /** When the limit lifts (ms), when the provider said. */
    resets_at_ms?: number | null;
    /** Since when it has been in this state (ms). */
    since_ms: number;
}

export interface ChecklistItem {
    text: string;
    status: string;
}

/** A task another starts after, or one that starts after it (`AfterTask` in
 *  crates/srv-core/src/backend/storage/work_deps.rs). */
export interface KanbanAfter {
    id: string;
    num: number;
    title: string;
    state: TaskState;
    /** Its kind (`spec`, `research`, `build`, …; absent from an older srv). */
    kind?: string;
    /** The path of the document it wrote, empty when none. */
    doc?: string;
}

/** What srv learned about a task's PR (`WorkPr` in crates/srv-core/src/backend/storage/work_prs.rs). */
export interface KanbanPr {
    /** When it merged (ms), once srv has seen it. */
    merged_at?: number | null;
    /** The release that contains the merge (its tag), once one does. */
    released_in?: string;
    released_at?: number | null;
}

/** Who has to act next on a pull request (`WaitsOn` in crates/srv-core/src/backend/reviews.rs). */
export type KanbanWaitsOn = "person" | "author" | "reviewer" | "ci" | "queue" | "none" | "unknown";

/** A reviewer kind's latest verdict on a pull request (`PrVerdict`); `stale` when the head moved since. */
export interface KanbanPrVerdict {
    /** `bot`, `codex` or `person`. */
    by: string;
    /** `approved`, `changes_requested`, `commented` or another well-formed name. */
    state: string;
    head?: string;
    at: number;
    stale: boolean;
}

/** One pull request of a card (`WorkCardPr` in crates/srv-core/src/backend/storage/work_card_prs.rs). */
export interface KanbanCardPr {
    repo: string;
    number: number;
    /** Built by srv from `repo` and `number`. */
    url: string;
    /** `closed` is closed without merging. */
    state: "open" | "merged" | "closed";
    head?: string;
    review: "none" | "approved" | "changes_requested";
    checks: "none" | "pending" | "passing" | "failing";
    opened_at?: number | null;
    merged_at?: number | null;
    updated_at: number;
    /** Where the link came from: `holder`, `hand_in`, `event`, `read` or `person`. */
    source: string;
    /** The id of the agent who linked it, while holding the task or handing it in. Absent when that was not recorded. */
    linked_by?: string;
    /** Taken off the card by the holder or a person (srv keeps it so no event puts it back). */
    unlinked?: boolean;
    /** Whether srv follows it (false: a private repository with no GitHub connection). */
    followed?: boolean;
    /** The verdict of each reviewer kind srv was told of, who it waits on and why (absent from an older srv). */
    verdicts?: KanbanPrVerdict[];
    waits_on?: KanbanWaitsOn;
    /** `changes_requested`, `checks_failing`, `checks_running`, `no_review`, `review_stale`, `awaiting_accept`, `ready_to_merge`, ... */
    why?: string;
}

/** What srv derived from a card's pull requests (`pr_rollup`): the UI never recomputes the rule. */
export interface KanbanPrRollup {
    total: number;
    open: number;
    merged: number;
    closed_unmerged: number;
    state: "none" | "open" | "merged" | "closed";
    follow_up_open: boolean;
    /** A held task whose pull requests have all merged. */
    all_merged_waiting: boolean;
    /** What the pull request that blocks the card waits on, why, which it is (`owner/repo#12`) and how many other open ones the card has. */
    waits_on?: KanbanWaitsOn;
    why?: string;
    blocking?: string;
    waits_more?: number;
}

/** What srv counted for a card (`tokens`): token counts only, never a message or a value; the UI never recomputes them.
 *  Absent from an older srv. `calls` 0 means srv counts for this task and has seen no spend yet. */
export interface KanbanCardTokens {
    /** The sum of the five buckets below, up to `closed_at` once the task is released. */
    total: number;
    fresh_input: number;
    cache_read: number;
    cache_write: number;
    output: number;
    /** Where the provider reports thinking apart from output; absent otherwise. */
    thinking?: number;
    /** `cache_read / (cache_read + cache_write + fresh_input)`, 0 to 1; null when there was no input at all (a task that read nothing from the cache sends 0). */
    cache_hit: number | null;
    /** API calls counted. */
    calls: number;
    /** The tally is final: the task was released and its figure no longer moves. */
    final: boolean;
    /** Tokens counted after release, shown as a separate line; absent when none. */
    after_release?: number;
    /** The agents on this task whose provider reports no usage to srv: their share is not measured, not zero. */
    not_measured?: string[];
    /** Some counted calls come from a version known to under-report: the total is a lower bound. */
    lower_bound?: boolean;
    /** Review rounds by a reviewer that runs outside AgentMux, whose tokens are not counted. */
    outside_review_rounds?: number;
    /** A task closed without a release: its figure is final, and spend after that is "after it was cancelled" or "after it failed". Absent otherwise. */
    closed_as?: "cancelled" | "failed";
}

export interface KanbanCardFields {
    /** Its number on its board. */
    num: number;
    /** The board it is on: its id and its slug (absent from an older srv, which had one board). */
    board_id?: string;
    board?: string;
    /** How a message names it: `#12` on the default board, `work#12` elsewhere (absent from an older srv). */
    task_ref?: string;
    repo: string;
    branch: string;
    pr_url: string;
    rank?: number | null;
    review_required: boolean;
    checklist: ChecklistItem[];
    question: string;
    note: string;
    requested_by: string;
    /** `operator`, `agent`, `other` or `unknown`. */
    requested_by_kind: string;
    request_text: string;
    filed_by: string;
    last_reminded_at?: number | null;
    updated_at: number;
    /** The tasks it starts after, finished or not (absent from an older srv). */
    after?: KanbanAfter[];
    /** The tasks that start after it (absent from an older srv). */
    followers?: KanbanAfter[];
    /** Its PR's merge and release, once srv has seen them. */
    pr?: KanbanPr | null;
    /** Every pull request it lists, newest first, and what they add up to (absent from an older srv). */
    prs?: KanbanCardPr[];
    pr_rollup?: KanbanPrRollup;
    /** The tokens srv counted for it (absent from an older srv). */
    tokens?: KanbanCardTokens;
    /** The path of the spec or report it wrote (`links.doc`), empty when none. */
    doc?: string;
    /** The files it carries and the UI-change flag (absent from an older srv). */
    media?: KanbanMediaSummary;
    /** Its "done means" points and where they stand; absent for a card without any. */
    done?: KanbanCardDone | null;
}

/** One "done means" point (`CardPoint` in crates/srv-core/src/backend/storage/work_done.rs). */
export interface KanbanDonePoint {
    id: number;
    /** `evidence` is the holder's to show; `merged` and `checks` AgentMux reads itself. */
    kind: "evidence" | "merged" | "checks";
    text: string;
    standing: "met" | "unanswered" | "failed" | "waiting";
    /** What was said for it, and by whom; empty when nothing was. */
    evidence: string;
    by: string;
}

/** A card's points (`CardDone`). */
export interface KanbanCardDone {
    points: KanbanDonePoint[];
    met: number;
    /** Handed in, in Review only until a check turns true. */
    waiting: boolean;
    /** Handed in by a caller that said nothing about the points. */
    unanswered: boolean;
    holder_changed: boolean;
    /** The most often one point was sent back, and what was said the last time. */
    rounds: number;
    sent_back: string;
}

/** A point as it is filed: a sentence, or a check AgentMux makes itself. */
export type KanbanDoneWhen = string | { check: "merged" | "checks" };

/** A thumbnail on the card (`MediaPreview` in crates/srv-core/src/backend/storage/work_media.rs). */
export interface KanbanMediaPreview {
    sha256: string;
    kind: "image" | "recording";
    mime: string;
    /** Where the stored file is, for the Editor and the thumbnail; empty if srv could not say. */
    path: string;
    /** The small copy of an image, empty when there is none (an SVG, a recording). */
    thumb: string;
}

/** What the card shows of a task's media (`MediaSummary`). */
export interface KanbanMediaSummary {
    count: number;
    first: KanbanMediaPreview[];
    /** The task changes the UI, so handing it in for review needs media. */
    ui_change: boolean;
    /** Why it was handed in without media, when it was. */
    no_media_reason: string;
}

/** One attached file, as `kanban.task` lists it (`MediaItem`). */
export interface KanbanMediaItem {
    id: number;
    work_id: string;
    sha256: string;
    name: string;
    kind: "image" | "recording";
    mime: string;
    size: number;
    caption: string;
    attached_by: string;
    attempt: number;
    at: number;
    /** When it was removed; it then has no path. */
    removed_at?: number | null;
    /** Who removed it: "operator", or an agent's name. */
    removed_by?: string;
    path: string;
    thumb: string;
}

export interface KanbanAgent {
    /** Its id (the slug), which a task names it by; `display` is the name to show. */
    name: string;
    /** Its display name ("Tess" for "tess-2"), absent from an older srv or with no definition. */
    display?: string | null;
    uid?: string | null;
    block_id: string;
    state: KanbanAgentState;
    /** The colour its definition keeps (`#rrggbb`), absent from an older srv. */
    color?: string | null;
    /** When it went quiet (unix ms): it holds work and has done nothing for the quiet time. Absent when it is not. */
    quiet_since_ms?: number | null;
    /** Why it can't work (out of quota, signed out), when it can't. */
    unavailable?: KanbanUnavailable | null;
}

/** One part of a task's time: where it was from `at` until the next row's `at` (`work_steps.rs`). */
export interface KanbanTaskStep {
    /** The display name of `who`, when AgentMux knows it. */
    who_name?: string;
    at: number;
    /** A board source (`progress`, `needs`, …), or `cancelled` or `failed`. */
    step: string;
    waiting: boolean;
    /** The task ended here: no time runs after it. */
    ended: boolean;
    who: string;
    /** Rebuilt from the task's history, not saved as it happened. */
    rebuilt: boolean;
}

export interface KanbanTask {
    id: string;
    /** The steps it went through, oldest first: on `kanban.task`, and on a list asked for them (absent from an older srv). */
    steps?: KanbanTaskStep[];
    /** Why its factory has not started it, in words; absent when nothing is in the way. */
    start_why?: string;
    /** The row's version: it differs when anything the list sends of the task differs (absent from an older srv). */
    v?: string;
    title: string;
    payload: string;
    kind: string;
    target_agent: string;
    target_agent_uid: string;
    priority: number;
    state: TaskState;
    claimed_by: string;
    claimed_by_uid: string;
    /** The display names of the holder and of the agent it is for, absent from an older srv. */
    claimed_by_name?: string | null;
    target_agent_name?: string | null;
    claim_expires?: number | null;
    attempts: number;
    max_attempts: number;
    created_by: string;
    created_at: number;
    updated_at: number;
    result: string;
    card: KanbanCardFields;
    /** The agent holding it, when one does and it is registered here. */
    holder: KanbanAgent | null;
    /** Why that agent can't work, when it can't. */
    holder_unavailable?: KanbanUnavailable | null;
    /** Set on a Done task accepted in the last 7 days, whoever accepted it: it can be reopened. */
    reopen_by?: { name: string; you: boolean } | null;
    /** Set on a Done task an agent accepted, in the last 7 days. */
    accepted_by?: KanbanAcceptedBy | null;
}

/** An agent's acceptance. */
export interface KanbanAcceptedBy {
    name: string;
    /** The history line's body: the agent's note, and that it was its own work when it was. */
    said: string;
    at: number;
}

/** An epic with how its tasks stand (`EpicSummary` in crates/srv-core/src/backend/storage/work_epics.rs). */
export interface KanbanEpic {
    num: number;
    /** "E3". */
    epic_ref: string;
    name: string;
    goal: string;
    done_when: string[];
    owner: string;
    owner_uid: string;
    /** The owner's stored colour, when it has one. */
    owner_color?: string;
    state: "open" | "closed";
    done: number;
    doing: number;
    todo: number;
    /** Tasks that wait on a person. */
    waiting: number;
    added_recently: number;
    /** Cancelled ones too, which no count includes. */
    task_ids: string[];
}

/** One board in the picker (`board_json` in crates/srv/src/server/work_boards.rs). */
export interface KanbanBoardInfo {
    id: string;
    /** Lowercase letters, digits and hyphen: what a ref says (`work#12`). */
    slug: string;
    name: string;
    /** `local` (this machine); `lan` and `cloud` come with sync. */
    tier: string;
    readable: boolean;
    /** The agents that see it; empty means all. Each is a UID, or a name kept as written. */
    agents: string[];
    /** The display names of the entries that are UIDs, absent from an older srv. */
    agent_names?: Record<string, string>;
    default: boolean;
    archived: boolean;
    /** Has a factory record; only in a `boards_only` answer, and absent from an older srv. */
    factory?: boolean;
    /** Tasks not finished, and all tasks. */
    open: number;
    total: number;
    /** While a delete waits out its countdown: when it happens (ms). */
    pending_delete_at?: number | null;
    /** The stage set in use (the stored one, or the default eight); absent from an older srv. */
    stages?: KanbanStageSet;
    /** Goes up with each change of the stages: an editor sends the one it read, so a stale one is refused. */
    stages_rev?: number;
    /** No stage set is stored (or the stored one can't be used): the board shows the default eight. */
    stages_default?: boolean;
    /** Why a stored set can't be used, when it can't. */
    stages_error?: string | null;
    /** The latest changes to the board itself (today its stages), newest first. */
    history?: KanbanBoardEvent[];
}

/** One line of a board's history: `actor` is an agent's id, and empty for the operator, whose name is never recorded. */
export interface KanbanBoardEvent {
    at: number;
    actor: string;
    actor_kind: "agent" | "operator" | string;
    kind: string;
    body: string;
}

export interface KanbanBoard {
    tasks: KanbanTask[];
    agents: KanbanAgent[];
    /** Every board there is (absent from an older srv, which had one). */
    boards?: KanbanBoardInfo[];
    /** The board the tasks are of: its slug, or `all`. */
    board?: string;
    /** The slug of the default board. */
    default_board?: string | null;
    /** The colours of agents tasks name that aren't running here, by uid (absent from an older srv). */
    agent_colors?: Record<string, string>;
    /** The newest change, to tell whether anything moved. */
    stamp: number;
    now: number;
    /** True when `tasks` holds only the rows changed since a revision, or one older-finished page (absent on a full list). */
    partial?: boolean;
    /** Present on an older-finished page request. */
    page?: "finished" | null;
    /** Whether older finished tasks remain to page (full list: older than the live window; page: after this page). */
    finished_more?: boolean | null;
    /** Number of tasks the full list holds now (on a delta, capped by the server's list limit); a mismatch after
     *  merging the in-window held tasks (capped the same way) means a task was deleted and the follower resyncs. */
    task_total?: number | null;
    /** The server's task cap for this delta's full list, so the held count is compared capped too. */
    task_limit?: number | null;
    /** Agent uid -> display name, so unchanged rows pick up a renamed agent on merge. */
    names?: Record<string, string> | null;
}

/** One unavailable-holder group in a `counts_only` answer. */
export interface KanbanNeedsGroup {
    block_id?: string;
    uid?: string;
    claimed_by_uid?: string;
    counts?: Record<string, number>;
    count?: number;
}

/** The counts-only payload: per-board Needs-you counts beyond unavailable holders, and those holder groups. */
export interface KanbanNeedsCounts {
    needs_by_board?: Record<string, number>;
    unavailable?: KanbanNeedsGroup[];
}

/** Answer of `kanban.list` with `counts_only: true`. */
export interface KanbanCountsAnswer {
    counts?: KanbanNeedsCounts;
    /** The counted tasks, when asked for with `needs_tasks`; absent from an older srv. */
    tasks?: KanbanTask[];
    now?: number;
}

export interface KanbanEvent {
    id: number;
    work_id: string;
    at: number;
    actor: string;
    actor_kind: string;
    kind: string;
    from_state: string;
    to_state: string;
    body: string;
}

/** What one stage, cause, or agent and model took (`tokens_detail`): counts only. */
export interface KanbanTokenPart {
    /** A stage's source id (`progress`), a cause (`tool:Read`, `rebuilt`) or `agent model`. */
    name: string;
    total: number;
    calls: number;
}

/** The waste signals srv counted for a task: counts, never a path or a text. */
export interface KanbanTokenWaste {
    rework_rounds: number;
    ci_rounds: number;
    outside_review_rounds: number;
    repeated_reads: number;
    compactions: number;
    rebuilt_calls: number;
    rebuilt_tokens: number;
    total_tokens: number;
    /** What each tool's answers added to the prompt: calls, total and largest growth. */
    tools: { tool: string; calls: number; total: number; largest: number }[];
}

/** A task's tally split every way srv keeps it, largest first; the spend after release is in none of the lists. */
export interface KanbanTokensDetail {
    stages: KanbanTokenPart[];
    causes: KanbanTokenPart[];
    agents: KanbanTokenPart[];
    waste: KanbanTokenWaste;
}

export interface KanbanTaskDetail {
    task: KanbanTask;
    events: KanbanEvent[];
    /** Every file the task carries, oldest first, the removed ones marked (absent from an older srv). */
    media?: KanbanMediaItem[];
    /** Where the task's tokens went (absent from an older srv, or for a task with no spend counted). */
    tokens_detail?: KanbanTokensDetail;
    /** The task's current gate marks, newest first (absent with none, or from an older srv). */
    gate_marks?: KanbanTaskGateMark[];
}

/** One of a task's gate marks, with its gate's id and name (`kanban.task`). */
export interface KanbanTaskGateMark extends KanbanGateMark {
    gate: string;
    label: string;
}

/** A set of task totals as a median and a 90th percentile (`kanban.tokens`). */
export interface KanbanTokensSpread {
    tasks: number;
    median: number;
    p90: number;
}

/** `kanban.tokens`: what a board's tasks spent in a range, all counts (the spec's section 5.3). */
export interface KanbanTokensRollup {
    /** The board's slug, or `all`. */
    board: string;
    range: "7d" | "30d" | "all";
    /** The tasks whose pull request merged: a task's several pull requests count once. */
    merged: KanbanTokensSpread;
    /** The task kinds with a merged task, largest median first. */
    by_kind: Array<KanbanTokensSpread & { kind: string }>;
    /** Tokens by source stage over the tasks in range, largest first; the spend after release is not in it. */
    stages: Array<{ name: string; total: number }>;
    /** Null when there was no input. */
    cache_hit: number | null;
    /** Tasks in range with no counted spend. */
    not_counted: number;
    /** Present (true) when the board held more tasks than one roll-up reads: the oldest were left out. */
    partial?: boolean;
    /** Closed without merging, listed apart: not in `merged`. */
    apart: { cancelled: { tasks: number; total: number }; failed: { tasks: number; total: number } };
    /** The five heaviest tasks; `ref` as the board names it (`#12`, `work#12`). */
    top: Array<{ ref: string; title: string; total: number }>;
}

/** One stage source's counts (`kanban.stage-counts`): a source is a column id's work, before a board's
 *  stage set groups sources into stages. */
export interface KanbanStageCount {
    /** The source: `backlog`, `research`, `specd`, `progress`, `needs`, `review`, `merged` or `released`. */
    stage: string;
    count: number;
    /** Of `count`, the tasks on hold. */
    held: number;
    /** When the longest-unchanged task there last changed (ms), or null when empty. */
    oldest_updated_at: number | null;
    /** The median task tally there, or null when no task there has counted spend. */
    median_tokens: number | null;
}

/** `kanban.stage-counts`: per source counts for one board (or `all`), without reading the whole board. */
export interface KanbanStageCounts {
    /** The board's slug, or `all`. */
    board: string;
    now: number;
    stages: KanbanStageCount[];
    /** How many tasks wait at each tracked gate (absent from an older srv). */
    gates?: KanbanGateCount[];
    /** The factory graph as data (absent from an older srv). */
    graph?: KanbanFactoryGraph;
}

/** What a gate's mark is worth now: `passed` counts; the others are shown as what they are and do not. */
export type KanbanGateMarkEffect = "passed" | "passed_unattested" | "passed_stale" | "reset" | "failed";

/** One agent's mark of one task at a gate (the Factory MuxAPI spec 2.1). */
export interface KanbanGateMark {
    /** The task's ref on its board (`#12`, `work#12`). */
    task: string;
    state: "passed" | "failed";
    effect: KanbanGateMarkEffect;
    /** The agent that marked it, never the person. */
    by: string;
    at: number;
    note?: string;
    /** A person's own words, only as this machine heard them. */
    quote?: { person: string; text: string; at: number };
}

/** One tracked gate's waiting count (`kanban.stage-counts`). A gate that needs marks is tracked once it has one (`source: "marked"`). */
export interface KanbanGateCount {
    id: string;
    /** Tasks at the gate's stage that have not passed it (waiting and failing). */
    count: number;
    /** Present for a marked gate. */
    tracked?: boolean;
    source?: "marked";
    waiting?: number;
    failing?: number;
    passed_recent?: number;
    /** The newest marks, newest first. */
    recent?: KanbanGateMark[];
}

/** The stage graph as data (SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §3): nodes are stage sources. */
export interface KanbanFactoryGraph {
    /** `drone` names the Drone that automates the stage, where the graph definition has one (step 3). */
    nodes: Array<{ id: string; stage: string; drone?: string }>;
    edges: Array<{ from: string; to: string; kind: string }>;
    gates: Array<{
        id: string;
        after: string;
        tracked: boolean;
        /** The gate's own name, for a gate the app has no words for; a stored factory also carries who/needs/resets_on. */
        label?: string;
        /** Who may mark it: the app computes it, any agent, or it needs a person's own quoted words. */
        who?: "computed" | "agent" | "person";
        resets_on?: "new_head" | "none";
        needs?: "computed" | "marks";
    }>;
}

/** `kanban.act`'s request: one of the operator's moves. */
export interface KanbanActRequest {
    action:
        | "create"
        | "edit"
        | "move"
        | "start"
        | "answer"
        | "accept"
        | "send_back"
        | "reopen"
        | "cancel"
        | "retry"
        | "track"
        | "release"
        | "reassign"
        | "media_remove"
        | "ui_change"
        | "pr_link"
        | "pr_unlink"
        | "pr_unmatched"
        | "pr_dismiss"
        | "board_create"
        | "board_edit"
        | "board_archive"
        | "board_unarchive"
        | "board_default"
        | "board_delete"
        | "board_cancel_delete"
        | "epic_create"
        | "epic_take_out";
    id?: string;
    title?: string;
    payload?: string;
    agent?: string;
    hold?: boolean;
    review?: boolean;
    repo?: string;
    kind?: string;
    priority?: number;
    rank?: number;
    text?: string;
    block_id?: string;
    /** create, edit: the tasks it starts after, by id or number; edit replaces the list. */
    after?: string[];
    /** release, reassign: the operator read the warning (the task has a branch or PR) and wants it anyway. */
    confirm?: boolean;
    /** create: "spec" or "research" files that task and a build that starts after it. */
    first?: "spec" | "research";
    /** cancel, a spec or research task: what happens to the tasks waiting on it. */
    followers?: "cancel" | "hold";
    /** media_remove: the file to take off the task. */
    media_id?: number;
    /** pr_link, pr_unlink, pr_dismiss: the pull request, as an address or `owner/repo#12`; or give `repo` and `number`. */
    pr?: string;
    number?: number;
    /** ui_change: whether the task changes the UI. */
    ui_change?: boolean;
    /** create, edit: the "done means" points. */
    done_when?: KanbanDoneWhen[];
    /** create: the board to file on; move: the board to move the task to; board_*: the board acted on (name or slug). */
    board?: string;
    /** move to a board: remove the dependencies the task has, which stay inside one board. */
    drop_deps?: boolean;
    /** board_create, board_edit: the display name; the slug stays unless `slug` is given. */
    name?: string;
    slug?: string;
    /** board_edit: the agents that see the board; `[]` means all. */
    agents?: string[];
    /** board_edit: the whole new stage set, the stages back to the default, and the revision the editor read. */
    stages?: KanbanStageSet;
    stages_reset?: boolean;
    stages_rev?: number;
}

export interface KanbanActResult {
    ok: boolean;
    /** release, reassign: nothing changed; the words to ask the operator, who answers by acting again with `confirm`. */
    confirm?: string;
    id?: string;
    num?: number;
    attempt?: number;
    /** pr_link, pr_unlink, pr_dismiss: whether anything changed (false when it was already so). */
    changed?: boolean;
    /** pr_unmatched: the pull requests no card has, newest first. */
    unmatched?: KanbanUnmatchedPr[];
}

/** A pull request that no card claimed: shown for a person to link to a task or dismiss. */
export interface KanbanUnmatchedPr {
    repo: string;
    number: number;
    url: string;
    state: "open" | "merged" | "closed";
    /** The agent the tag named, when it is one of this computer's. */
    agent_id: string;
    /** The task reference the pull request carried, as written. */
    task_ref: string;
    /** Why no card matched, in words. */
    why: string;
    updated_at: number;
    last_seen: number;
}
