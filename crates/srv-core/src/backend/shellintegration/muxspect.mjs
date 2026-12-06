#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// muxspect — live introspection into the CURRENT running AgentMux instance's
// process/turn state. Sibling to muxlog (history) — muxspect answers "what is
// this instance doing right now," not "what happened."
//
// Phase 1 of docs/specs/SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md:
// queries the instance the caller is ALREADY inside (via $AGENTMUX_LOCAL_URL /
// $AGENTMUX_AUTH_KEY, inherited from the environment exactly the way
// agentmux-mcp already does for every other /api/v1/* route — no new IPC, no
// new auth scheme). Phase 2a of docs/specs/SPEC_MUXSPECT_CROSS_TIER_INSTANCE_
// INSPECTION_2026_09_02.md adds `muxspect instances` (every live AgentMux
// instance on this machine) and `--channel <name>`, which asks one of them
// instead: the instance you are in forwards the read to it.
//
// Deployed by agentmux-srv next to muxlog.mjs (~/.agentmux/shell/muxspect.mjs);
// the bash/zsh/pwsh/fish `muxspect` functions delegate here. Run standalone
// with `node muxspect.mjs ...` (works from any subshell, unlike the shell
// function) — but only from within a pane whose environment already carries
// $AGENTMUX_LOCAL_URL/$AGENTMUX_AUTH_KEY (an agent pane, or any shell pane for
// the URL — the auth key specifically is only injected for agent-CLI-type
// controllers today, see crates/srv/src/server/agent_handlers/input.rs).

import { pathToFileURL } from "node:url";

import { agentmuxFetch, readAgentmuxEnv } from "./lib/muxclient.mjs";

const USAGE = `muxspect — live process/turn-state introspection for the current AgentMux instance

Usage:
  muxspect                        same as 'muxspect list'
  muxspect list [--json]          summary of every controller-backed block
  muxspect describe <block_id> [--json]
                                  full detail for one block (process status,
                                  controller status, OS process tree)
  muxspect watch <block_id>       poll 'describe' every 2s until Ctrl+C
  muxspect dock <block_id> [--json]
                                  Activity Dock ToolNode status snapshot for
                                  one block — diagnoses stuck 'running'
                                  entries (SPEC_MUXSPECT_DOCK_DIAGNOSIS_
                                  AND_REMEDIATION_2026_08_06.md)
  muxspect dock clear <block_id> <node_id>
                                  force-clear one stuck dock entry, live, in
                                  whatever renderer currently has that block
                                  open — no pane reload needed. muxspect's
                                  only mutating command; see the spec above.
  muxspect conversations [--json]  every agent's most recent activity across
                                  host, cross-channel, LAN, and connected WAN
                                  in one glance — host/cross-channel entries
                                  include a last-message preview; LAN/WAN
                                  are liveness-only for now
                                  (SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_
                                  VISIBILITY_2026_08_21.md Phase A)
  muxspect conversation <agent> [--json]
                                  read the tail transcript of one agent by
                                  name — resolves host first, then
                                  cross-channel (other AgentMux channels on
                                  this same host); does not reach LAN/WAN
  muxspect find <block_id_or_agent> [--json]
                                  which running instance(s), if any, have a
                                  controller/dispatch matching this block id
                                  or agent name — checks this instance first
                                  (ANY controller type), then every other
                                  channel via the shared reactive registry
                                  (agent-registered blocks ONLY on the
                                  cross-channel tier — a non-agent controller,
                                  e.g. a plain shell, in another channel isn't
                                  findable by block_id there). No forwarded
                                  call unless a channel actually matches. A
                                  UUID-shaped query is sent as block_id;
                                  anything else as agent name
                                  (SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22.md,
                                  Ext 4 of REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_
                                  INSPECTION_2026_08_22.md)
  muxspect verify-sender <agent_name> [--json]
                                  is an agent named <agent_name> currently
                                  REGISTERED, and via what tier (spawner /
                                  host / cross-channel / lan / wan)?
                                  Registry-liveness only — NOT cryptographic
                                  sender verification; does not replace
                                  checking a JEKT's own TRUST=/SIG= fields
                                  (SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md).
                                  Exits non-zero unless the verdict is
                                  'found'.
  muxspect layout [tab_id] [--json]
                                  the PERSISTED layout tree for every tab (or
                                  one), as an indented outline: direction,
                                  size, minimized/magnified flags, block ids —
                                  plus the layout doctor's verdict on each
                                  tree. Answers "what does the layout actually
                                  look like right now" without reading
                                  db_layout out of SQLite by hand. Note it
                                  reports what is PERSISTED, which can lag
                                  what the frontend is currently rendering.
                                  Exits non-zero if any tree has violations.
  muxspect browsers [--sample <seconds>] [--detail] [--json]
                                  which page each renderer of this instance
                                  draws, with CPU over the sample (default 3 s),
                                  whether Chromium thinks the page is visible,
                                  and what animations run: the question 'which
                                  renderer is busy, and why' with no DevTools
                                  and no restart, on a release build too. A
                                  person's page shows its origin only. --detail
                                  adds each page's main-thread time by kind of
                                  work. A page the browser discarded or the
                                  window froze is listed as such, never asked.
  muxspect work [state] [--json]  the Muxqueue backlog — the shared work queue
                                  any agent can add to and any agent can claim
                                  (REPORT_UNIVERSAL_AGENT_WORK_QUEUE_2026_09_01.md).
                                  Optional state filter: open | claimed | done |
                                  failed | cancelled. Shows who holds what, how
                                  many attempts each item has burned, and the
                                  result/reason recorded on it. Answers "what is
                                  outstanding, and is anything stuck" without
                                  claiming anything yourself — this command is
                                  strictly read-only. Shows the 500
                                  most-recently-updated items and says so
                                  explicitly when there may be more, rather
                                  than presenting a truncated view as the
                                  whole backlog.
  muxspect migrations [--json]    the migration doctor for THIS instance's
                                  data dir: every migration's applied/pending
                                  state and, for applied ones, the same
                                  post-condition verdict
                                  'agentmux-srv migrate --verify' gives
                                  (ok / MISMATCH / error / n/a) — without
                                  stopping the app or hunting for the srv
                                  binary. A MISMATCH is "recorded as applied
                                  but the data isn't there", the failure the
                                  hardening spec was written about. Read-only.
                                  Exits 3 on any MISMATCH or error, matching
                                  the CLI (docs/incident/RUNBOOK_MIGRATION_
                                  RECOVERY_2026_09_07.md §4).
  muxspect memory [--json]        the server's own memory: what the operating
                                  system has given it, how much of that it has
                                  allocated and not freed, and the count and
                                  estimated size of each structure that grows
                                  with use (kept events, subagent events,
                                  caches), largest first. The same reading the
                                  'srv memory' log line carries every five
                                  minutes. Read-only.
  muxspect instances [--json]     every live AgentMux instance on this
                                  machine: channel, version, pid, agents,
                                  uptime (yours is marked '*'). Includes a
                                  channel with no agent in it. A dev build
                                  started by 'task dev' has a data home of
                                  its own, so it is listed only by itself.
  muxspect --channel <name> <command>
                                  run a read against another instance on this
                                  machine instead of the one you are in. For
                                  list, describe, watch, dock, layout, browsers
                                  and verify-sender; name it as 'muxspect
                                  instances' shows it. Never dock clear.
  muxspect help                   this message

Requires $AGENTMUX_LOCAL_URL and $AGENTMUX_AUTH_KEY in the environment.

IMPORTANT (reagent P1 on PR #2380): the bare 'muxspect' shell FUNCTION is
only defined in INTERACTIVE terminal panes (it's sourced from the shell
rcfile), but those panes only get $AGENTMUX_LOCAL_URL, not
$AGENTMUX_AUTH_KEY — so the function loads there but auth fails. Agent-CLI
tool calls (the primary intended use — an agent inspecting its own running
instance) get BOTH env vars, but tool-spawned shells don't source the
rcfile, so the 'muxspect' function isn't defined there either. Until a
Phase 2 fix wires this up properly, the ONLY invocation that reliably works
today is calling the deployed core directly by path (same caveat muxlog
itself documents for tool-spawned subshells):
  node ~/.agentmux/shell/muxspect.mjs list
See docs/specs/SPEC_MUXSPECT_LIVE_INTROSPECTION_TOOL_2026_08_01.md for the
full story and the planned fix.`;

/// How many queue items `muxspect work` asks for. The server clamps to 500, so
/// this is the practical ceiling. Threaded into renderWork rather than being
/// compared against a second hardcoded literal there — that duplication is how
/// a truncation warning silently stops matching the request that caused it.
const WORK_LIST_LIMIT = 500;

function fail(msg) {
    console.error(`muxspect: ${msg}`);
    process.exit(1);
}

function requireEnv() {
    const { url, authKey } = readAgentmuxEnv();
    if (!url || !authKey) {
        fail(
            "$AGENTMUX_LOCAL_URL / $AGENTMUX_AUTH_KEY not set — run this from inside an AgentMux agent pane.\n" +
            "muxspect asks the instance you're running in; 'muxspect instances' lists the others on this machine and --channel <name> asks one of them."
        );
    }
    return { url, authKey };
}

// Ext 5 of docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md:
// this session hit `muxspect conversations` 404ing because the running srv
// predated that route, with nothing saying so — every response now carries
// an `x-agentmux-srv-version` header (server/mod.rs's version_header
// middleware) stamping the instance's own version. Printed to STDERR (not
// stdout) on every call so it never pollutes piped/parsed `--json` output,
// and folded into the error message specifically for a 404 — the one status
// a version mismatch is most likely to explain.
export function logSrvVersion(resp) {
    const v = resp.headers.get("x-agentmux-srv-version");
    if (v) console.error(`[srv v${v}]`);
    return v;
}

// The commands `--channel` can aim at another instance: the read routes the
// server forwards (`forwardable_muxspect_routes` in server/routes.rs).
export const CHANNEL_COMMANDS = ["list", "describe", "watch", "dock", "layout", "verify-sender", "browsers"];

// Set from `--channel` for the whole run; every apiGet then names it.
let activeChannel;

/** `urlPath` asking for `channel`'s instance instead of this one. */
export function withChannel(urlPath, channel) {
    if (!channel) return urlPath;
    return `${urlPath}${urlPath.includes("?") ? "&" : "?"}channel=${encodeURIComponent(channel)}`;
}

/** The version line for a response: this instance's, or the other one's when forwarded. */
function logResponseVersion(resp) {
    if (!activeChannel) return logSrvVersion(resp);
    const v = resp.headers.get("x-agentmux-forwarded-srv-version");
    console.error(`[channel ${activeChannel}${v ? `, srv v${v}` : ""}]`);
    return v;
}

async function apiGet(url, authKey, urlPath) {
    let resp;
    try {
        ({ resp } = await agentmuxFetch(url, authKey, withChannel(urlPath, activeChannel), { agentToken: readAgentmuxEnv().agentToken }));
    } catch (e) {
        fail(`could not reach ${url} — instance unreachable (${e.message})`);
    }
    const srvVersion = logResponseVersion(resp);
    if (!resp.ok) {
        const body = await resp.text().catch(() => "");
        const versionHint =
            resp.status === 404 && srvVersion
                ? ` (${activeChannel ? `channel ${activeChannel}` : "this instance"} is running srv v${srvVersion} — a 404 here may mean it predates this command; check you're not talking to a stale build)`
                : "";
        fail(`request failed (${resp.status}): ${body || resp.statusText}${versionHint}`);
    }
    return resp.json();
}

// `dock clear` is muxspect's first mutating call — see
// docs/specs/SPEC_MUXSPECT_DOCK_DIAGNOSIS_AND_REMEDIATION_2026_08_06.md §2.
// Same shape as apiGet (same auth header, same fail()-on-non-2xx contract,
// including on the handler's 404 "no such node" response — from the CLI's
// perspective, "the clear didn't happen" is a failure worth a non-zero exit).
async function apiPost(url, authKey, urlPath, body) {
    let resp;
    try {
        ({ resp } = await agentmuxFetch(url, authKey, urlPath, { method: "POST", body, agentToken: readAgentmuxEnv().agentToken }));
    } catch (e) {
        fail(`could not reach ${url} — instance unreachable (${e.message})`);
    }
    const srvVersion = logSrvVersion(resp);
    if (!resp.ok) {
        const respBody = await resp.text().catch(() => "");
        const versionHint =
            resp.status === 404 && srvVersion
                ? ` (this instance is running srv v${srvVersion} — a 404 here may mean it predates this command; check you're not talking to a stale build)`
                : "";
        fail(`request failed (${resp.status}): ${respBody || resp.statusText}${versionHint}`);
    }
    return resp.json();
}

function ageString(lastComputedMs) {
    if (!lastComputedMs) return "unknown";
    const ageMs = Date.now() - lastComputedMs;
    if (ageMs < 0) return "0s"; // clock skew — never print a negative age
    if (ageMs < 1000) return `${ageMs}ms`;
    if (ageMs < 60_000) return `${Math.round(ageMs / 1000)}s`;
    return `${Math.round(ageMs / 60_000)}m`;
}

function renderList(data) {
    const blocks = data.blocks ?? [];
    if (blocks.length === 0) {
        console.log("(no controller-backed blocks in this instance)");
        return;
    }
    // "pane_type" reflects static pane classification, NOT live turn
    // activity — that's what `lifecycle` is for (`lifecycle_from` maps
    // turn_active=true straight to Lifecycle::Running; see
    // crates/srv-core/src/broker/process.rs). A column literally named "turn"
    // showing pane-type instead of turn state was reviewed as misleading
    // (codex P2 on PR #2380) — `list`'s ProcessStatus rows don't carry
    // BlockControllerRuntimeStatus::turn_active at all (that needs
    // `describe`), so this renames rather than fetching it at extra cost.
    //
    // Uses the server-computed `is_agent` field, NOT the raw
    // `is_agent_pane` flag — subprocess/persistent/acp controllers can
    // report `is_agent_pane: false` even though those controller types are
    // always agents; reimplementing that classification rule in JS instead
    // of reusing ProcessStatus::is_agent() mislabeled exactly those three
    // types as "term" (codex P2 on PR #2380, second round).
    // "last_error" — the last thing that happened to this block was an
    // unrecovered spawn/execution error (muxspect_handlers.rs's
    // last_error_frame). Distinct from lifecycle/confidence (liveness): a
    // block can be `lifecycle: unknown` for perfectly healthy reasons
    // (idle, never opened) — this column is what disambiguates "idle"
    // from "wedged, fix available" at a glance, which is the whole point
    // (docs/reports/REPORT_MUXSPECT_SPAWN_REFUSAL_DIAGNOSIS_EXTENSION_2026_08_03.md §3.2).
    const rows = blocks.map((b) => ({
        block_id: b.block_id,
        type: b.controller_type || "?",
        lifecycle: b.lifecycle,
        pane_type: b.is_agent ? "agent" : "term",
        confidence: b.liveness_confidence,
        age: ageString(b.last_computed_ms),
        last_error: b.last_error ? `yes (${ageString(b.last_error.written_ms)})` : "-",
    }));
    const cols = ["block_id", "type", "lifecycle", "pane_type", "confidence", "age", "last_error"];
    const widths = Object.fromEntries(
        cols.map((c) => [c, Math.max(c.length, ...rows.map((r) => String(r[c]).length))])
    );
    const line = (r) => cols.map((c) => String(r[c]).padEnd(widths[c])).join("  ");
    console.log(line(Object.fromEntries(cols.map((c) => [c, c]))));
    for (const r of rows) console.log(line(r));
    console.log(`\n(as of query time — each row's own 'age' shows how stale its computed status is)`);
}

function renderDescribe(data) {
    const ps = data.process_status ?? {};
    const cs = data.controller_status;
    console.log(`block_id:            ${data.block_id}`);
    console.log(`lifecycle:           ${ps.lifecycle ?? "unknown"}  (computed ${ageString(ps.last_computed_ms)} ago)`);
    console.log(`controller_type:     ${ps.controller_type || "(no controller)"}`);
    console.log(`is_agent:            ${data.is_agent ?? false}  (raw is_agent_pane: ${ps.is_agent_pane ?? false})`);
    console.log(`liveness_confidence: ${ps.liveness_confidence ?? "none"}`);
    console.log(`tracking_confidence: ${data.tracking_confidence}`);
    if (cs) {
        console.log(`\ncontroller status:`);
        console.log(`  shellprocstatus:   ${cs.shellprocstatus || "(none)"}`);
        console.log(`  shellprocexitcode: ${cs.shellprocexitcode}`);
        console.log(`  turn_active:       ${cs.turn_active ?? false}`);
        console.log(`  spawn_ts_ms:       ${cs.spawn_ts_ms ?? "(never spawned)"}`);
    } else {
        console.log(`\ncontroller status:   (no controller for this block_id)`);
    }
    const processes = data.processes ?? [];
    console.log(`\nprocesses (${processes.length}):`);
    if (processes.length === 0) {
        console.log(`  (none tracked)`);
    } else {
        for (const p of processes) {
            console.log(`  pid=${p.pid}  rss=${Math.round(p.rss_bytes / 1024)}KB  ${p.command || "(unknown command)"}`);
        }
    }
    // The actual "why" for a block with no live controller/process — see
    // muxspect_handlers.rs's last_error_frame. Printed last, since it's
    // usually the answer someone's here for precisely when everything
    // above it is empty.
    if (data.last_error) {
        console.log(`\nlast_error:`);
        console.log(`  message: ${data.last_error.message}`);
        console.log(`  source:  ${data.last_error.source}`);
        console.log(`  age:     ${ageString(data.last_error.written_ms)}`);
    } else {
        console.log(`\nlast_error:           (none)`);
    }
}

// Like ageString, but for a duration already expressed in ms (the `dock`
// endpoint returns `age_ms` directly, not a timestamp to diff against
// Date.now() — using ageString here would silently compute a bogus value).
function msToAge(ms) {
    if (ms < 1000) return `${ms}ms`;
    if (ms < 60_000) return `${Math.round(ms / 1000)}s`;
    return `${Math.round(ms / 60_000)}m`;
}

/**
 * `verify-sender` tier 0 — zero round-trip, checked before any network
 * call. A `task dev` instance's own `AGENTMUX_CHANNEL` (e.g.
 * "dev-agenta-background-task-dashboard-intelligence-6c345e93dbc777e1")
 * and `AGENTMUX_RUNTIME_MODE` ("dev:agenta-background-task-dashboard-
 * intelligence") encode which dev-build/worktree slug this instance was
 * launched from.
 *
 * IMPORTANT — this is a NAMING-CONVENTION HEURISTIC, not an attested
 * identity: `AGENTMUX_CHANNEL`/`AGENTMUX_RUNTIME_MODE` are derived from
 * whatever branch/slug name was used to create the `task dev` instance,
 * not from any launcher-signed or otherwise authenticated "spawned by"
 * record. A dev branch coincidentally or deliberately named e.g.
 * `agenta-unrelated-work` would make a claimed sender named `AgentA`
 * match here even if AgentA never spawned this instance (codex review on
 * PR #2702, P1). Treat a `tier: "spawner"` result as a coordination hint
 * for the common case (a task-dev instance checking the agent whose
 * worktree it's obviously running from), NOT as proof — same caveat as
 * every other tier this command reports (see [`checkSpawnerTier`]'s
 * caller for why this command has no `trust`/`verified` field at all). A
 * real fix would need the launcher to inject an authenticated
 * `AGENTMUX_SPAWNED_BY` value at instance-creation time rather than this
 * inferring it from a name string; out of scope here — see
 * docs/specs/SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md's non-goals.
 *
 * Returns `null` (fall through to the network tiers) when neither env var
 * is set, or set but doesn't match `name`. Exported (pure) for
 * muxspect.test.mjs.
 */
export function checkSpawnerTier(name, env) {
    const needle = name.toLowerCase();
    const channel = env.AGENTMUX_CHANNEL || "";
    const runtimeMode = env.AGENTMUX_RUNTIME_MODE || "";
    const channelMatch = channel.toLowerCase().match(/^dev-([a-z0-9]+)-/);
    const runtimeMatch = runtimeMode.toLowerCase().match(/^dev:([a-z0-9]+)-/);
    const spawner = channelMatch?.[1] ?? runtimeMatch?.[1];
    if (!spawner || spawner !== needle) return null;
    return { name, status: "found", tier: "spawner", channel: channel || undefined };
}

// `verify-sender` reports REGISTRY LIVENESS only — does an agent named X
// currently exist in the discovery data. It performs NO cryptographic
// check and is NOT the JEKT protocol's own sender-authentication
// mechanism, which is per-message, automatic, and already computes a real
// `TRUST=`/`SIG=` value on every delivered jekt (HMAC-SHA256 host tier /
// Ed25519 LAN, cross-channel and same-account WAN / pinned Ed25519 reagent
// WAN — see https://docs.agentmux.ai/internals/jekt-protocol/). A
// `status: "found"` result here means "an agent by this name is
// currently registered" — it does NOT mean a specific JEKT claiming
// FROM=X was actually sent by X. Deliberately no `trust`/`verified` field
// in the output for exactly this reason (reagentx-workflow review on PR
// #2702, P1 — an earlier version reused `host-verified`/`network-claimed`,
// which collided with that real, stronger, cryptographic guarantee).
function renderVerifySender(data) {
    console.log(`sender: ${data.name}`);
    console.log(`status: ${data.status}`);
    if (data.tier) console.log(`tier:   ${data.tier}`);
    if (data.last_seen_ms !== undefined && data.last_seen_ms !== null) {
        console.log(`last_seen: ${ageString(data.last_seen_ms)} ago`);
    }
    if (data.channel) console.log(`channel: ${data.channel}`);
    if (data.local_url) console.log(`local_url: ${data.local_url}`);
    if (data.status === "not_found") {
        console.log(`\nno agent named '${data.name}' found on any tier (spawner, host, cross-channel, lan, wan).`);
    } else if (data.status === "stale") {
        console.log(`\nfound but heartbeat is stale.`);
    }
    console.log(`\nNote: this is a registry-liveness check, not cryptographic sender verification.`);
    console.log(`Check the JEKT's own TRUST=/SIG= fields for that (see https://docs.agentmux.ai/internals/jekt-protocol/).`);
}

// `conversations` — see SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_
// 2026_08_21.md Phase A. host/cross-channel rows carry a preview + turn
// state; lan/wan rows are liveness-only (no remote-read protocol yet for
// those tiers) — rendered with a "(remote — use 'conversation <agent>' once
// supported)" placeholder rather than blank cells, so the gap is obvious
// rather than looking like missing data.
function renderConversations(data) {
    const agents = data.agents ?? [];
    if (agents.length === 0) {
        console.log("(no agents found on any tier)");
        return;
    }
    const rows = agents.map((a) => ({
        name: a.name,
        tier: a.tier,
        turn: a.turn_active === true ? "active" : a.turn_active === false ? "idle" : "?",
        activity: a.last_activity_ms ? `${ageString(a.last_activity_ms)} ago` : "-",
        preview: a.remote_fetch_required
            ? "(remote — use 'conversation <agent>' once supported)"
            : (a.last_message_preview ?? "(no output yet)"),
    }));
    const cols = ["name", "tier", "turn", "activity"];
    const widths = Object.fromEntries(
        cols.map((c) => [c, Math.max(c.length, ...rows.map((r) => String(r[c]).length))])
    );
    const line = (r) => cols.map((c) => String(r[c]).padEnd(widths[c])).join("  ");
    console.log(line(Object.fromEntries(cols.map((c) => [c, c]))));
    for (const r of rows) {
        console.log(line(r));
        console.log(`  ${r.preview}`);
    }
}

// `conversation <agent>` — reuses the same `/agentmux/reactive/transcript`
// response `GetAgentTranscript` returns, just rendered for a human. `tier`
// is present as of Phase A (host | cross-channel); older srv builds
// predating this change won't send it — printed only when present.
function renderConversation(data) {
    console.log(`agent:       ${data.agent}`);
    if (data.tier) console.log(`tier:        ${data.tier}`);
    if (data.channel) console.log(`channel:     ${data.channel}`);
    console.log(`turn_active: ${data.turn_active ?? false}`);
    const lines = data.lines ?? [];
    console.log(`\n--- transcript tail (${lines.length}${data.truncated ? ", truncated" : ""}) ---`);
    for (const l of lines) console.log(l);
}

// `find <block_id_or_agent>` — Ext 4 of REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_
// INSPECTION_2026_08_22.md / SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22.md.
// `results` is empty when nothing matched anywhere — a legitimate "not
// found on this host, in any known channel" answer, not an error.
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

// `found: false` (cross-channel only) means the shared registry pointed at
// a channel, but the forwarded describe's own lifecycle came back "unknown"
// — the remote ProcessBroker has no controller for this block_id at all,
// i.e. the registry entry was fresh enough to survive the staleness filter
// srv-side but the block itself is already gone. Shown, not hidden — but
// not counted toward "genuinely found" for the summary line or exit code.
function renderFind(data) {
    const { block_id, agent } = data.query ?? {};
    console.log(`query: ${block_id ? `block_id=${block_id}` : `agent=${agent}`}`);
    const results = data.results ?? [];
    const live = results.filter((r) => r.found !== false);
    if (results.length === 0) {
        console.log("\nnot found on this host, in any known channel.");
        return;
    }
    if (live.length === 0) {
        console.log(`\nnot found — ${results.length} registry match${results.length === 1 ? "" : "es"} pointed at a channel, but the block is already gone there.`);
    } else {
        console.log(`\nfound in ${live.length} place${live.length === 1 ? "" : "s"}:`);
    }
    for (const r of results) {
        const staleNote = r.found === false ? " — gone (registry match, but remote lifecycle is 'unknown')" : "";
        console.log(`\n--- ${r.tier}${r.channel ? ` (${r.channel})` : ""}${staleNote} ---`);
        console.log(`  block_id: ${r.block_id}`);
        if (r.agent_id) console.log(`  agent_id: ${r.agent_id}`);
        if (r.tier === "host" && r.process_status) {
            console.log(`  lifecycle: ${r.process_status.lifecycle ?? "unknown"}`);
            console.log(`  controller_type: ${r.process_status.controller_type ?? "(none)"}`);
        }
        if (r.tier === "cross-channel") {
            if (r.describe) {
                const ps = r.describe.process_status ?? {};
                console.log(`  lifecycle: ${ps.lifecycle ?? "unknown"}`);
                console.log(`  controller_type: ${ps.controller_type ?? "(none)"}`);
            } else {
                console.log(`  (matched in the shared registry, but the forwarded describe call didn't respond in time — channel may be busy or gone)`);
            }
        }
    }
}

function renderDock(data) {
    console.log(`block_id: ${data.block_id}`);
    const nodes = data.nodes ?? [];
    if (nodes.length === 0) {
        console.log("(no tracked dock nodes for this block)");
        return;
    }
    const rows = nodes.map((n) => ({
        node_id: n.node_id,
        tool: n.tool_name,
        status: n.status,
        age: msToAge(n.age_ms),
        stuck: n.stuck ? "STUCK?" : "",
        bg: n.run_in_background ? "bg" : "",
    }));
    const cols = ["node_id", "tool", "status", "age", "stuck", "bg"];
    const widths = Object.fromEntries(
        cols.map((c) => [c, Math.max(c.length, ...rows.map((r) => String(r[c]).length))])
    );
    const line = (r) => cols.map((c) => String(r[c]).padEnd(widths[c])).join("  ");
    console.log(line(Object.fromEntries(cols.map((c) => [c, c]))));
    for (const r of rows) console.log(line(r));
    if (rows.some((r) => r.stuck)) {
        console.log(`\nSTUCK? nodes: 'running' past the promotion threshold with nothing srv-side backing this block.`);
        console.log(`Clear one with: muxspect dock clear ${data.block_id} <node_id>`);
    }
    // issue #2518: a 'bg' row's status is the RAW ToolNode status, terminal
    // ("success") within ~a second — it can NEVER show STUCK? here even if
    // the real dock row has been showing 'running' for hours, because the
    // srv has no visibility into whether this node's <task-notification>
    // ever arrived (that reclassification happens entirely client-side).
    // A long-`age` 'bg' row with status=success is worth checking by hand
    // in the actual UI even though this table reads clean.
    if (rows.some((r) => r.bg)) {
        console.log(`\nbg rows: backgrounded launches — STUCK? never applies to these (server can't see the dock's own <task-notification> tracking). Check the live UI by hand if one looks old.`);
    }
}

/**
 * Render `muxspect work` — the Muxqueue backlog.
 *
 * Exported (pure apart from console output) for muxspect.test.mjs, same as
 * renderLayout below, so the failure paths are tested rather than asserted.
 */
// NOTE on error handling, and a pattern that does NOT apply here (reagent P2 on
// PR #2903): `renderLayout` below carries an explicit `if (data.error)` branch
// because ITS handler deliberately returns 200-with-{error} for a store
// failure. `/agentmux/work` does not — `handle_work_list` returns HTTP 500 with
// {"error": ...}, which `apiGet` already turns into
// `fail("request failed (500): {...}")` and a non-zero exit, printing the
// server's own message.
//
// An earlier revision of this function copied that branch anyway. It was
// unreachable via the real endpoint, and it had a unit test asserting a
// response shape production never produces — which is worse than having no
// branch at all, because it looks like the failure mode is covered. Removed
// rather than made reachable: the 500 path is already correct and informative.
export function renderWork(data, stateFilter, limit) {
    const items = data.items ?? [];
    if (!items.length) {
        // Distinguish "nothing at all" from "nothing MATCHING", so a filtered
        // query never reads as an empty queue.
        console.log(stateFilter ? `no ${stateFilter} items` : "queue is empty");
        return;
    }

    const now = Date.now();
    const isExpired = (it) =>
        it.state === "claimed" && it.claim_expires && it.claim_expires <= now;
    // An expired lease does NOT always mean "returns to the pool". The reaper
    // parks an item whose attempts are already spent as `failed` instead of
    // reopening it, so promising a comeback for those is exactly the kind of
    // false reassurance this command exists to prevent (Codex P2 on PR #2903 —
    // the same over-promise made in WorkRelease's acknowledgement on #2902,
    // repeated here in the renderer).
    const isDoomed = (it) => isExpired(it) && (it.attempts ?? 0) >= (it.max_attempts ?? 0);

    console.log(`${items.length} item(s)${stateFilter ? ` (state=${stateFilter})` : ""}\n`);
    for (const it of items) {
        const holder = it.claimed_by ? ` held-by=${it.claimed_by}` : "";
        const attempts = `${it.attempts ?? 0}/${it.max_attempts ?? 0}`;
        // A claimed row whose lease is already in the past is the interesting
        // pathology: nobody is working it, and it stays invisible to `list`
        // until the next claim reaps it. Call that out rather than making the
        // reader compare timestamps by eye.
        let expired = "";
        if (isDoomed(it)) {
            expired = "  LEASE EXPIRED, ATTEMPTS SPENT (will be parked as failed, NOT reoffered)";
        } else if (isExpired(it)) {
            expired = "  LEASE EXPIRED (returns to the pool on the next claim)";
        }
        console.log(`${it.id}  ${it.state}${holder}  attempts=${attempts}${expired}`);
        console.log(`  ${it.title}`);
        if (it.kind) console.log(`  kind=${it.kind}`);
        if (it.target_agent) console.log(`  target-agent=${it.target_agent}`);
        if (it.target_group) console.log(`  target-group=${it.target_group}`);
        if (it.not_before && it.not_before > now) {
            console.log(`  deferred until ${new Date(it.not_before).toISOString()}`);
        }
        // The completion trace for a done item, the reason for a
        // failed/released one — the field WorkComplete calls the only record
        // that the work happened.
        if (it.result) console.log(`  -> ${it.result}`);
        console.log("");
    }

    const reclaimable = items.filter((it) => isExpired(it) && !isDoomed(it)).length;
    const doomed = items.filter(isDoomed).length;
    if (reclaimable) {
        console.log(
            `${reclaimable} item(s) hold an EXPIRED lease — their claimant is gone. ` +
                `They return to the pool the next time any agent claims from the queue.`,
        );
    }
    if (doomed) {
        console.log(
            `${doomed} item(s) hold an EXPIRED lease AND have spent every attempt — ` +
                `the next reap parks them as failed. They will NOT be offered again; ` +
                `re-enqueue if the work still matters.`,
        );
    }

    // The caller asked for `limit` items and got exactly that many, so there
    // are probably more (Codex P2 on PR #2903). Silence here would make a
    // truncated view look like the complete backlog — the specific failure this
    // command exists to avoid, since `work` is meant to answer "what is
    // outstanding" and older open items sort last under `updated_at DESC`.
    if (limit && items.length >= limit) {
        console.log(
            `\nShowing the ${items.length} most recently updated item(s) — there may be MORE. ` +
                `Older open work and older expired claims sort last and are cut off here. ` +
                `Narrow with a state filter (muxspect work open) or use --json against the ` +
                `API directly for a full sweep.`,
        );
    }
}

/** Bytes as megabytes with one decimal; a figure the platform does not give is "unknown". */
function megabytes(bytes) {
    return bytes === null || bytes === undefined ? "unknown" : `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * Render `muxspect memory` (`GET /api/v1/muxspect/memory`): what the operating system has given
 * srv, what srv has allocated and not freed, and each counted structure, largest first. Memory the
 * system has committed far above what is allocated is kept by the heap, not held by a structure.
 *
 * Exported for muxspect.test.mjs. Pure apart from console output.
 */
export function renderMemory(data) {
    const proc = data.process ?? {};
    const heap = data.heap;
    console.log(`srv memory, ${uptimeString((data.uptime_secs ?? 0) * 1000)} after start`);
    console.log(`  private:   ${megabytes(proc.private_bytes)}`);
    console.log(`  resident:  ${megabytes(proc.resident_bytes)}`);
    console.log(`  threads:   ${proc.threads ?? "unknown"}`);
    console.log(`  handles:   ${proc.handles ?? "unknown"}`);
    if (heap) {
        console.log(`  allocated and not freed: ${megabytes(heap.live_bytes)} in ${heap.live_blocks} allocations`);
        console.log(`  allocated since start:   ${megabytes(heap.allocated_total_bytes)}`);
        console.log(
            `  allocations of 1 MB or more: ${heap.large_count}, ${megabytes(heap.large_total_bytes)} together, the largest ${megabytes(heap.largest_bytes)}`,
        );
    } else {
        console.log("  allocated and not freed: not counted by this server");
    }
    const structures = data.structures ?? [];
    console.log(`  counted structures: ${megabytes(data.counted_bytes ?? 0)} (counting took ${data.census_ms ?? 0} ms)`);
    for (const s of structures) {
        const lists = s.groups ? ` in ${s.groups} lists` : "";
        console.log(`    ${megabytes(s.bytes).padStart(10)}  ${s.name}: ${s.count}${lists}`);
    }
}

/**
 * Render `muxspect migrations` — the migration doctor report
 * (`GET /api/v1/muxspect/migrations`, the same producer as
 * `agentmux-srv migrate --verify`). One line per migration in registry
 * order; a MISMATCH or error is shouted, not left for the reader to spot in
 * a column, because that row IS the answer to "why is my data missing".
 *
 * Exported for muxspect.test.mjs. Pure apart from console output.
 */
export function renderMigrations(data) {
    const rows = data.migrations ?? [];
    const s = data.summary ?? {};
    console.log(`data dir: ${data.data_dir ?? "?"}`);
    console.log(`${rows.length} migration(s) — ${s.applied ?? 0} applied, ${s.pending ?? 0} pending` +
        (s.unknown ? `, ${s.unknown} UNKNOWN (tracking store unreadable)` : "") + "\n");
    for (const m of rows) {
        // A verdict only exists for applied migrations; pending rows have
        // nothing to verify yet and say so by omission.
        let verdict = "";
        if (m.verify === "MISMATCH") verdict = "  MISMATCH — recorded applied, effect is NOT there";
        else if (m.verify === "error") verdict = "  ERROR — check could not run";
        else if (m.verify) verdict = `  verify=${m.verify}`;
        console.log(`${m.id}  [${m.scope}]  ${m.state}${verdict}`);
        if (m.detail) console.log(`    ${m.detail}`);
    }
    for (const err of data.tracking_errors ?? []) {
        console.log(`\ntracking state unreadable: ${err}`);
    }
    console.log(
        `\nverify: ${s.checked ?? 0} applied checked — ${s.ok ?? 0} ok, ${s.mismatch ?? 0} mismatch, ` +
            `${s.error ?? 0} error, ${s.not_verifiable ?? 0} not verifiable`,
    );
    if ((s.mismatch ?? 0) > 0 || (s.error ?? 0) > 0) {
        console.log(
            "At least one applied migration failed its post-condition. This is the " +
                "\"marker says done, data isn't there\" shape — see " +
                "docs/incident/RUNBOOK_MIGRATION_RECOVERY_2026_09_07.md §4-§5 before touching anything. " +
                "Nothing here has been changed; this command is read-only.",
        );
    }
}

/**
 * Render `muxspect layout` — the persisted pane tree per tab as an indented
 * outline, plus the layout doctor's verdict.
 *
 * Exported (pure apart from console output) for muxspect.test.mjs, so the
 * failure paths are testable rather than asserted.
 */
export function renderLayout(data) {
    // A whole-request failure (the store couldn't be read at all) comes back
    // as 200 + {error} with NO `layouts` key — see handle_muxspect_layout for
    // why it isn't a 4xx. Without this branch it fell through to "no layouts
    // found" and exit 0, reporting success for exactly the on-disk failure
    // this command exists to surface (reagent P1 on PR #2856).
    if (data.error) {
        console.error(`layout: ${data.error}`);
        return;
    }
    const layouts = data.layouts ?? [];
    if (!layouts.length) {
        console.log("no layouts found");
        return;
    }
    for (const l of layouts) {
        if (l.error) {
            console.log(`tab ${l.tab_name ?? l.tab_id}  \u2716 ${l.error}`);
            continue;
        }
        const verdict = l.healthy ? "healthy" : `${l.violations.length} violation(s)`;
        console.log(
            `tab ${l.tab_name ?? l.tab_id}  (${l.leaf_count} pane(s), ` +
                `${l.minimized_leaf_count} minimized)  ${verdict}`
        );
        for (const v of l.violations ?? []) console.log(`  ! ${v}`);
        for (const n of l.nodes ?? []) {
            const indent = "  ".repeat(n.depth + 1);
            const flags = [];
            if (n.locked) flags.push("minimized");
            // Only meaningful on a branch — a leaf's own locked flag already
            // says it, and repeating it there would be noise.
            if (n.kind === "branch" && n.effectively_minimized) flags.push("all-minimized");
            if (n.id === l.magnified_node_id) flags.push("magnified");
            const tail = flags.length ? `  [${flags.join(", ")}]` : "";
            const label =
                n.kind === "leaf"
                    ? `leaf ${n.block_id ? n.block_id.slice(0, 8) : "(no block)"}`
                    : `${n.flex_direction} (${n.child_count})`;
            console.log(`${indent}${label}  size=${n.size}${tail}`);
        }
        console.log("");
    }
}

/**
 * Split argv into `{ cmd, sub, blockId, nodeId, json, help }`,
 * flags-and-positionals separated regardless of ordering. Flags can
 * legally appear before OR after the positional args (both 'muxspect
 * describe --json <id>' and 'muxspect --json describe <id>' are natural to
 * type) — filtering them out first, then reading command/args
 * positionally, is what makes both orders work; indexing into the raw,
 * flag-interspersed argv (the original implementation) silently ran
 * 'list' instead of 'describe' — or picked up a flag string as the
 * block_id — depending on where the flag landed (reagent P2 on PR #2380).
 *
 * `dock clear <block_id> <node_id>` doesn't fit the flat `{cmd, blockId}`
 * shape the other subcommands use (three positionals after the flag
 * filter, not two) — `sub` disambiguates `dock <block_id>` (read) from
 * `dock clear <block_id> <node_id>` (write) so `main()` doesn't have to
 * re-parse positional[1] itself.
 *
 * Exported (pure, no I/O) for muxspect.test.mjs.
 */
export function parseArgs(argv) {
    const { channel, rest } = splitChannelFlag(argv);
    const { sample, rest: args } = splitSampleFlag(rest);
    argv = args;
    const detail = argv.includes("--detail") ? true : undefined;
    const json = argv.includes("--json");
    const help = argv.includes("--help") || argv.includes("-h");
    const positional = argv.filter((a) => !a.startsWith("-"));
    const cmd = positional[0] ?? "list";
    let sub, blockId, nodeId;
    if (cmd === "dock" && positional[1] === "clear") {
        sub = "clear";
        blockId = positional[2];
        nodeId = positional[3];
    } else {
        blockId = positional[1];
    }
    return { cmd, sub, blockId, nodeId, json, help, channel, sample, detail };
}

/**
 * Pull `--channel <name>` (or `--channel=<name>`) out of argv, wherever it sits, so its value
 * is never read as a positional. `channel` is `undefined` when absent, `""` when the flag has
 * no value (the caller reports that).
 */
export function splitChannelFlag(argv) {
    const rest = [];
    let channel;
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--channel") {
            const value = argv[i + 1];
            if (value === undefined || value.startsWith("-")) channel = "";
            else {
                channel = value;
                i++;
            }
        } else if (a.startsWith("--channel=")) {
            channel = a.slice("--channel=".length);
        } else {
            rest.push(a);
        }
    }
    return { channel, rest };
}

/** `--channel` is only meaningful for the reads the server forwards; say so for the rest. */
export function channelProblem(cmd, sub, channel) {
    if (channel === undefined) return null;
    if (channel === "") return "--channel needs a name — 'muxspect instances' lists them";
    if (cmd === "dock" && sub === "clear") return "dock clear changes the instance it runs in, so it never takes --channel";
    if (!CHANNEL_COMMANDS.includes(cmd)) {
        return `'${cmd}' does not take --channel (only ${CHANNEL_COMMANDS.join(", ")} do)`;
    }
    return null;
}

/**
 * Pull `--sample <seconds>` (or `--sample=<seconds>`) out of argv so its value is never read as a
 * positional. `sample` is `undefined` when absent and `NaN` when the value is not a number (the
 * caller reports that).
 */
export function splitSampleFlag(argv) {
    const rest = [];
    let sample;
    const seconds = (text) => (text.trim() === "" ? NaN : Number(text));
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--sample") {
            // A missing value, or the next flag, is not a number: and the flag is not swallowed.
            const value = argv[i + 1];
            if (value === undefined || value.startsWith("-")) {
                sample = NaN;
            } else {
                sample = seconds(value);
                i++;
            }
        } else if (a.startsWith("--sample=")) {
            sample = seconds(a.slice("--sample=".length));
        } else {
            rest.push(a);
        }
    }
    return { sample, rest };
}

/** The request path for `muxspect browsers`: the sample length and whether to read the counters. */
export function browsersPath(sample, detail) {
    const params = [];
    if (sample !== undefined) params.push(`sample=${encodeURIComponent(String(sample))}`);
    if (detail) params.push("detail=1");
    return `/api/v1/muxspect/browsers${params.length ? `?${params.join("&")}` : ""}`;
}

/** What the VISIBLE column says: the page's own answer, or why it gave none. */
function browserVisible(r) {
    switch (r.answer) {
        case "answered":
            return r.visibility ?? "-";
        case "no_answer":
            return "no answer 1.5 s";
        case "failed":
            return `failed${r.error ? `: ${r.error}` : ""}`;
        default:
            return r.answer; // asleep, frozen, unknown
    }
}

/** The PAGE column: AgentMux's own page by its title, a person's page by its origin only. */
function browserPage(r) {
    const name = r.role === "browser-pane" ? r.origin || "(no address)" : r.title || r.label;
    return r.frame ? `${name} (frame)` : name;
}

function browserAnimations(r) {
    if (r.animations === undefined || r.animations === null) return "-";
    const kinds = (r.kinds ?? []).length ? ` css: ${r.kinds.join(", ")}` : "";
    return `${r.animations}${kinds}`;
}

/**
 * Render `muxspect browsers`: one row per renderer (and one per browser with no page), busiest
 * first, then the rest of the instance for scale. Exported for muxspect.test.mjs.
 */
export function renderBrowsers(data) {
    if (data.error) {
        console.error(`browsers: ${data.error}`);
        return;
    }
    const rows = data.browsers ?? [];
    if (!rows.length) {
        console.log("no browsers listed (the window host has none, or none has reported a renderer yet)");
        return;
    }
    const cols = ["PID", "CPU%", "ROLE", "PAGE", "VISIBLE", "ANIMATIONS (running)", "SHARED"];
    const table = rows.map((r) => [
        r.pid == null ? "-" : String(r.pid),
        r.cpu_pct == null ? (r.pid == null ? "-" : "?") : r.cpu_pct.toFixed(1),
        r.role,
        browserPage(r),
        browserVisible(r),
        browserAnimations(r),
        (r.shared_with ?? []).length ? `also ${r.shared_with.join(", ")}` : "-",
    ]);
    const widths = cols.map((c, i) => Math.max(c.length, ...table.map((t) => t[i].length)));
    const line = (cells) => cells.map((c, i) => c.padEnd(widths[i])).join("  ").trimEnd();
    console.log(line(cols));
    for (const t of table) console.log(line(t));
    for (const r of rows.filter((x) => x.cpu_note)) console.log(`  pid ${r.pid ?? "-"} (${r.label}): no CPU figure, ${r.cpu_note}`);
    for (const r of rows.filter((x) => x.main_thread_pct)) {
        const parts = Object.entries(r.main_thread_pct).map(([k, v]) => `${k.replace(/Duration$/, "")} ${v.toFixed(1)}%`);
        console.log(`  pid ${r.pid ?? "-"} main thread: ${parts.join("  ")}`);
    }
    if (data.others) {
        console.log(
            `${data.others.processes} other AgentMux processes (GPU, network service, window host, srv, launcher): ` +
                `${data.others.cpu_pct.toFixed(1)}% together, for scale`,
        );
    }
    if (data.page_facts === false) console.log("note: the window host gave no page facts (an older build?), so pages are shown by role only");
    console.log(`CPU is percent of one core over ${Number(data.sample_secs).toFixed(1)} s.`);
}

/** A long uptime as days, hours and minutes: '2d 3h', '5h 12m', '40s'. */
export function uptimeString(ms) {
    if (!Number.isFinite(ms) || ms < 0) return "?";
    const s = Math.floor(ms / 1000);
    const [d, h, m] = [Math.floor(s / 86400), Math.floor((s % 86400) / 3600), Math.floor((s % 3600) / 60)];
    if (d > 0) return `${d}d ${h}h`;
    if (h > 0) return `${h}h ${m}m`;
    return m > 0 ? `${m}m` : `${s}s`;
}

/** `muxspect instances`: one row per live instance on this machine. */
export function renderInstances(data) {
    const rows = data.instances ?? [];
    if (data.error) console.log(`note: ${data.error}`);
    if (rows.length === 0) {
        console.log("no live AgentMux instances listed on this machine");
        return;
    }
    const cols = ["CHANNEL", "VERSION", "PID", "AGENTS", "UPTIME"];
    const table = rows.map((r) => [
        `${r.self ? "*" : " "} ${r.channel}`,
        r.version ?? "",
        String(r.pid ?? ""),
        String(r.agent_count ?? ""),
        uptimeString(r.uptime_ms),
    ]);
    const widths = cols.map((c, i) => Math.max(c.length + (i === 0 ? 2 : 0), ...table.map((t) => t[i].length)));
    const line = (cells) => cells.map((c, i) => c.padEnd(widths[i])).join("  ").trimEnd();
    console.log(line(cols.map((c, i) => (i === 0 ? `  ${c}` : c))));
    for (const t of table) console.log(line(t));
    console.log("\n* = the instance you are in");
}

async function main() {
    const { cmd, sub, blockId, nodeId, json, help, channel, sample, detail } = parseArgs(process.argv.slice(2));

    if (cmd === "help" || help) {
        console.log(USAGE);
        return;
    }

    const problem = channelProblem(cmd, sub, channel);
    if (problem) fail(problem);
    activeChannel = channel;

    // Handled before the unconditional requireEnv() below — tier 0
    // (checkSpawnerTier) is a pure env-var check that shouldn't need
    // $AGENTMUX_LOCAL_URL/$AGENTMUX_AUTH_KEY at all; only the fallback to
    // the srv-backed tiers (1-4) needs them.
    if (cmd === "verify-sender") {
        const senderName = blockId;
        if (!senderName) fail("verify-sender requires an agent name — 'muxspect verify-sender <agent_name>'");
        // Tier 0 reads THIS pane's environment; another instance's is not in it.
        const spawnerVerdict = channel ? null : checkSpawnerTier(senderName, process.env);
        const data = spawnerVerdict ?? (await (async () => {
            const { url, authKey } = requireEnv();
            return apiGet(url, authKey, `/api/v1/muxspect/verify-sender?name=${encodeURIComponent(senderName)}`);
        })());
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderVerifySender(data);
        if (data.status !== "found") process.exitCode = 1;
        return;
    }

    const { url, authKey } = requireEnv();

    if (cmd === "browsers") {
        if (Number.isNaN(sample)) fail("--sample needs a number of seconds, for example 'muxspect browsers --sample 5'");
        const data = await apiGet(url, authKey, browsersPath(sample, detail));
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderBrowsers(data);
        if (data.error) process.exitCode = 1;
        return;
    }

    if (cmd === "instances") {
        const data = await apiGet(url, authKey, "/api/v1/muxspect/instances");
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderInstances(data);
        return;
    }

    if (cmd === "list") {
        const data = await apiGet(url, authKey, "/api/v1/muxspect/list");
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderList(data);
        return;
    }

    if (cmd === "work") {
        // The sole positional arg is an optional state filter. Validated here
        // rather than passed through blindly: a typo like `muxspect work opne`
        // would otherwise return an empty list that reads exactly like "the
        // queue is empty", which is the wrong answer to a different question.
        const stateFilter = blockId ?? "";
        const VALID = ["open", "claimed", "done", "failed", "cancelled"];
        if (stateFilter && !VALID.includes(stateFilter)) {
            fail(`unknown state '${stateFilter}' — expected one of: ${VALID.join(", ")}`);
        }
        const data = await apiGet(
            url,
            authKey,
            `/agentmux/work?state=${encodeURIComponent(stateFilter)}&limit=${WORK_LIST_LIMIT}`,
        );
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderWork(data, stateFilter, WORK_LIST_LIMIT);
        return;
    }

    if (cmd === "memory") {
        const data = await apiGet(url, authKey, "/api/v1/muxspect/memory");
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderMemory(data);
        return;
    }

    if (cmd === "migrations") {
        const data = await apiGet(url, authKey, "/api/v1/muxspect/migrations");
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderMigrations(data);
        // Mirror `migrate --verify`'s exit code so scripts can gate on it the
        // same way whether they ran the CLI or this.
        if (data.exit_code) process.exitCode = data.exit_code;
        return;
    }

    if (cmd === "conversations") {
        const data = await apiGet(url, authKey, "/api/v1/muxspect/conversations");
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderConversations(data);
        return;
    }

    if (cmd === "conversation") {
        const agentName = blockId;
        if (!agentName) fail("conversation requires an agent name — 'muxspect conversation <agent>'");
        const data = await apiGet(url, authKey, `/agentmux/reactive/transcript?agent=${encodeURIComponent(agentName)}`);
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderConversation(data);
        return;
    }

    if (cmd === "find") {
        const query = blockId; // parseArgs puts the sole positional arg here
        if (!query) fail("find requires a block_id or agent name — 'muxspect find <block_id_or_agent>'");
        const isBlockId = UUID_RE.test(query);
        const params = isBlockId ? `block_id=${encodeURIComponent(query)}` : `agent=${encodeURIComponent(query)}`;
        const data = await apiGet(url, authKey, `/api/v1/muxspect/find?${params}`);
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderFind(data);
        // A cross-channel result with found:false (registry match, but the
        // remote lifecycle reads "unknown" — the block is already gone
        // there) doesn't count as a genuine find for exit-code purposes.
        const genuinelyFound = (data.results ?? []).some((r) => r.found !== false);
        if (!genuinelyFound) process.exitCode = 1;
        return;
    }

    if (cmd === "dock" && sub === "clear") {
        if (!blockId || !nodeId) fail("dock clear requires a block_id and node_id — 'muxspect dock clear <block_id> <node_id>'");
        const data = await apiPost(url, authKey, "/api/v1/muxspect/dock/clear", { block_id: blockId, node_id: nodeId });
        if (json) console.log(JSON.stringify(data, null, 2));
        else console.log(`cleared: node ${nodeId} in block ${blockId}`);
        return;
    }

    if (cmd === "dock") {
        if (!blockId) fail("dock requires a block_id — 'muxspect dock <block_id>'");
        const data = await apiGet(url, authKey, `/api/v1/muxspect/dock?block_id=${encodeURIComponent(blockId)}`);
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderDock(data);
        return;
    }

    if (cmd === "layout") {
        // `blockId` is muxspect's generic first positional; for this command
        // it is an optional tab id.
        const qs = blockId ? `?tab_id=${encodeURIComponent(blockId)}` : "";
        const data = await apiGet(url, authKey, `/api/v1/muxspect/layout${qs}`);
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderLayout(data);
        // A tree with violations is a real finding — exit non-zero so a
        // scripted caller notices without parsing stdout. `data.error` is the
        // whole-request failure (no `layouts` key at all); without it the
        // command exited 0 on a store-read failure.
        if (data.error || (data.layouts ?? []).some((l) => l.violations?.length || l.error)) {
            process.exitCode = 1;
        }
        return;
    }

    if (cmd === "describe") {
        if (!blockId) fail("describe requires a block_id — 'muxspect describe <block_id>'");
        const data = await apiGet(url, authKey, `/api/v1/muxspect/describe?block_id=${encodeURIComponent(blockId)}`);
        if (json) console.log(JSON.stringify(data, null, 2));
        else renderDescribe(data);
        return;
    }

    if (cmd === "watch") {
        if (!blockId) fail("watch requires a block_id — 'muxspect watch <block_id>'");
        console.log(`watching ${blockId} — Ctrl+C to stop\n`);
        for (;;) {
            const data = await apiGet(url, authKey, `/api/v1/muxspect/describe?block_id=${encodeURIComponent(blockId)}`);
            console.log(`--- ${new Date().toISOString()} ---`);
            renderDescribe(data);
            console.log("");
            await new Promise((r) => setTimeout(r, 2000));
        }
    }

    fail(`unknown command '${cmd}' — 'muxspect help' for usage`);
}

// Only run when executed directly (`node muxspect.mjs ...`) — importing this
// module (muxspect.test.mjs imports `parseArgs`) must not trigger a live
// network call / `process.exit`.
if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    main().catch((e) => fail(e?.message ?? String(e)));
}
