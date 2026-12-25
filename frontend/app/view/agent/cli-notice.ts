// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pane rows for an agent's CLI, from srv's own `system` frames
 * (`crates/srv-core/src/backend/cli_notice.rs`;
 * SPEC_LAUNCH_CONTEXT_WORKSPACE_RULE_AND_STARTUP_FILES_2026_09_30.md §6.3):
 *
 * - `agentmux_cli_install` — "Installing Claude Code 2.1.285…", then
 *   "Installed … (14 s)" or "Couldn't install …". Every frame of one install
 *   shares an `install_id`, so it is one row that updates in place.
 * - `agentmux_cli_version_changed` — "Claude Code updated: 2.1.218 →
 *   2.1.285", with a warning when the running version isn't the one AgentMux
 *   pins.
 * - `agentmux_container_start` — a container agent's container is coming up:
 *   "Downloading the agent image… 42%", "Starting the container…", then
 *   "Container ready (12 s)" or "Couldn't start the container". A `rebuilt` start-up removed the old
 *   container first, and the row says what that lost. Every frame of
 *   one start-up shares a `start_id`, so it is one row that updates in place.
 * - `agentmux_agent_ready` — a container agent is up and nothing is on its way to it: "Ready: send a
 *   message to start", so the pane never ends a start-up silent.
 * - `agentmux_container_image` — the container runs an older agent image than this AgentMux:
 *   "This container uses the 0.59.41 image" with an Update container button, then (one row, updated
 *   in place) "Container removed. The next message starts it from the 0.60.2 image", or, when AgentMux moved
 *   an idle agent's container itself, "Updated the container to the 0.60.2 image".
 * - `agentmux_container_limit` — a container's CPU or memory limit changed ("Memory limit set to 16 GB by Agent1"), or
 *   a process in it was stopped for going over its memory limit ("A process in this container was stopped: it ran out
 *   of its 8 GB memory limit") with a "Raise the limit" button. Each frame is its own row.
 * - `agentmux_container_caches` — a container agent's cache volumes (a developer agent's cargo registry and build
 *   output) hold 20 GiB or more ("This agent's build caches hold 24.0 GB") with a "Container settings" button. Sent
 *   once per agent per run of srv.
 * - `agentmux_mcp_left_out` — a container agent can write the folder of this host agent, so it takes its MCP
 *   servers, settings, instructions and skills from AgentMux only; the row names the servers its folder's own
 *   `.mcp.json` lists besides and counts the folder's other files, by kind
 *   (`crates/srv-core/src/backend/mcp_folder_rule.rs`, `host_agent_files.rs`). Each frame is its own row.
 * - `agentmux_gate_missing` — the agent's process runs its tools without the turn gate's hook
 *   (`crates/srv-core/src/backend/turn_gate_asked.rs`). Each frame is its own row.
 * - `agentmux_mcp_health` — the agent's AgentMux MCP server didn't connect and
 *   AgentMux is repairing it (`crates/srv-core/src/backend/mcp_health.rs`). Every
 *   frame of one episode shares an `episode`, so it is one row that updates.
 *
 * Shared by the live path (`useAgentStream.ts`) and replay
 * (`parseHistoryLines.ts`), like `session-outcome.ts`. The provider CLI never
 * emits these, so both intercept them before the translator.
 */

import { t } from "@/app/i18n/i18n";
import { formatBytes } from "@/util/format-bytes";
import { PROVIDERS } from "./providers/catalog";
import { cpuText, memoryText } from "./container-limits";
import type { CliNoticeNode } from "../../agent-model/types";

const CLI_INSTALL_SUBTYPE = "agentmux_cli_install";
const CLI_VERSION_CHANGED_SUBTYPE = "agentmux_cli_version_changed";
const MCP_HEALTH_SUBTYPE = "agentmux_mcp_health";
const MCP_LEFT_OUT_SUBTYPE = "agentmux_mcp_left_out";
/** The most server names one row lists; srv sends no more, and the row is drawn from a stored frame. */
const MOST_LEFT_OUT_NAMES = 20;
const CONTAINER_START_SUBTYPE = "agentmux_container_start";
const CONTAINER_IMAGE_SUBTYPE = "agentmux_container_image";
const CONTAINER_LIMIT_SUBTYPE = "agentmux_container_limit";
const CONTAINER_CACHES_SUBTYPE = "agentmux_container_caches";
const AGENT_READY_SUBTYPE = "agentmux_agent_ready";
const GATE_MISSING_SUBTYPE = "agentmux_gate_missing";

const MCP_STATES = ["healing", "restarting", "ok", "gave_up"] as const;
const CONTAINER_START_STATES = ["pulling", "starting", "ready", "failed"] as const;

function str(v: unknown): string | null {
    return typeof v === "string" && v.length > 0 ? v : null;
}

function frameTime(v: unknown): number | null {
    const parsed = typeof v === "string" ? Date.parse(v) : NaN;
    return Number.isNaN(parsed) ? null : parsed;
}

/** The CLI's own prefix on a failed compaction's reason; the row says it already. */
const COMPACTION_ERROR_PREFIX = "Error during compaction: ";

/**
 * A failed compaction: the CLI's `system/status` frame with
 * `compact_result: "failed"` (and `compact_error`). It is the only trace of
 * the failure — the turn then ends with `is_error: false` — so without a row
 * the user sees nothing. Other status frames (the `compacting` start and its
 * ~30 s heartbeat, a success) are not this. The frame's `uuid` makes the id
 * stable live and on replay; a frame without one is skipped.
 */
function compactionFailedNode(e: Record<string, unknown>, now: number): CliNoticeNode | null {
    if (e.compact_result !== "failed") return null;
    const uuid = str(e.uuid);
    if (!uuid) return null;
    const raw = str(e.compact_error);
    const error = raw?.startsWith(COMPACTION_ERROR_PREFIX) ? raw.slice(COMPACTION_ERROR_PREFIX.length) : raw;
    return {
        type: "cli_notice",
        id: `compaction-failed-${uuid}`,
        kind: "compaction_failed",
        // Claude Code's own frame names no provider; srv's for a Codex pane does.
        provider: str(e.provider) ?? "claude",
        error: error ?? undefined,
        timestamp: frameTime(e.timestamp) ?? now,
    };
}

/** One frame of a container's start-up (`agentmux_container_start`). */
function containerStartNode(e: Record<string, unknown>, provider: string, timestamp: number): CliNoticeNode | null {
    const startId = str(e.start_id);
    const startState = CONTAINER_START_STATES.find((s) => s === e.state);
    if (!startId || !startState) return null;
    return {
        type: "cli_notice",
        id: `container-start-${startId}`,
        kind: "container_start",
        provider,
        startState,
        percent: typeof e.percent === "number" ? e.percent : undefined,
        image: str(e.image) ?? undefined,
        rebuilt: e.rebuilt === true ? true : undefined,
        seconds: typeof e.seconds === "number" ? e.seconds : undefined,
        error: str(e.error) ?? undefined,
        timestamp,
    };
}

/** A container agent that is up and waiting for its first message (`agentmux_agent_ready`). */
function agentReadyNode(e: Record<string, unknown>, provider: string, timestamp: number): CliNoticeNode | null {
    const readyId = str(e.ready_id);
    if (!readyId) return null;
    return {
        type: "cli_notice",
        id: `agent-ready-${readyId}`,
        kind: "agent_ready",
        provider,
        seconds: typeof e.seconds === "number" ? e.seconds : undefined,
        timestamp,
    };
}

/** A process that runs its tools without the turn gate's hook (`agentmux_gate_missing`). */
function gateMissingNode(e: Record<string, unknown>, provider: string, timestamp: number): CliNoticeNode | null {
    const eventId = str(e.event_id);
    if (!eventId) return null;
    const inContainer = e.runtime === "container";
    return { type: "cli_notice", id: `gate-missing-${eventId}`, kind: "gate_missing", provider, inContainer, blockId: str(e.block_id) ?? undefined, timestamp };
}

/**
 * The node for a CLI notice frame, or `null` if `rawEvent` isn't one or is
 * malformed. `now` stands in for a frame with no usable timestamp (the live
 * path passes `Date.now()`, replay passes the line's own time or 0).
 */
export function parseCliNoticeFrame(rawEvent: unknown, now: number): CliNoticeNode | null {
    if (!rawEvent || typeof rawEvent !== "object") return null;
    const e = rawEvent as Record<string, unknown>;
    if (e.type !== "system") return null;
    if (e.subtype === "status") return compactionFailedNode(e, now);
    const provider = str(e.provider);
    if (!provider) return null;
    const timestamp = frameTime(e.timestamp) ?? now;

    if (e.subtype === CLI_INSTALL_SUBTYPE) {
        const installId = str(e.install_id);
        const version = str(e.version);
        const state = e.state === "installing" || e.state === "installed" || e.state === "failed" ? e.state : null;
        if (!installId || !version || !state) return null;
        return {
            type: "cli_notice",
            id: `cli-install-${installId}`,
            kind: "install",
            provider,
            version,
            state,
            seconds: typeof e.seconds === "number" ? e.seconds : undefined,
            error: str(e.error) ?? undefined,
            timestamp,
        };
    }
    if (e.subtype === CONTAINER_START_SUBTYPE) return containerStartNode(e, provider, timestamp);
    if (e.subtype === AGENT_READY_SUBTYPE) return agentReadyNode(e, provider, timestamp);
    if (e.subtype === GATE_MISSING_SUBTYPE) return gateMissingNode(e, provider, timestamp);
    if (e.subtype === CONTAINER_IMAGE_SUBTYPE) {
        const imageState = e.state === "outdated" || e.state === "updated" || e.state === "auto_updated" ? e.state : null;
        const blockId = str(e.block_id);
        const current = str(e.current);
        if (!imageState || !blockId || !current) return null;
        return {
            type: "cli_notice",
            id: `container-image-${blockId}`,
            kind: "container_image",
            provider,
            imageState,
            running: str(e.running) ?? undefined,
            current,
            blockId,
            timestamp,
        };
    }
    if (e.subtype === CONTAINER_LIMIT_SUBTYPE) {
        const limitState = e.state === "changed" || e.state === "oom" || e.state === "failed" ? e.state : null;
        const eventId = str(e.event_id);
        if (!limitState || !eventId) return null;
        return {
            type: "cli_notice",
            id: `container-limit-${eventId}`,
            kind: "container_limit",
            provider,
            limitState,
            memoryMb: typeof e.memory_mb === "number" ? e.memory_mb : undefined,
            cpus: typeof e.cpus === "number" ? e.cpus : undefined,
            by: str(e.by) ?? undefined,
            error: str(e.error) ?? undefined,
            blockId: str(e.block_id) ?? undefined,
            agentId: str(e.agent_id) ?? undefined,
            agentName: str(e.agent_name) ?? undefined,
            timestamp,
        };
    }
    if (e.subtype === CONTAINER_CACHES_SUBTYPE) {
        const eventId = str(e.event_id);
        if (!eventId || typeof e.bytes !== "number") return null;
        return {
            type: "cli_notice",
            id: `container-caches-${eventId}`,
            kind: "container_caches",
            provider,
            cacheBytes: e.bytes,
            blockId: str(e.block_id) ?? undefined,
            agentId: str(e.agent_id) ?? undefined,
            agentName: str(e.agent_name) ?? undefined,
            timestamp,
        };
    }
    if (e.subtype === MCP_HEALTH_SUBTYPE) {
        const episode = str(e.episode);
        const mcpState = MCP_STATES.find((s) => s === e.state);
        if (!episode || !mcpState) return null;
        return {
            type: "cli_notice",
            id: `mcp-health-${episode}`,
            kind: "mcp_health",
            provider,
            mcpState,
            step: typeof e.step === "number" ? e.step : undefined,
            error: str(e.error) ?? undefined,
            safeProfile: e.safe_profile === true,
            timestamp,
        };
    }
    if (e.subtype === CLI_VERSION_CHANGED_SUBTYPE) {
        const from = str(e.from);
        const to = str(e.to);
        if (!from || !to) return null;
        return {
            type: "cli_notice",
            id: `cli-version-${provider}-${from}-${to}-${str(e.timestamp) ?? "notime"}`,
            kind: "version_changed",
            provider,
            from,
            to,
            pinned: str(e.pinned),
            timestamp,
        };
    }
    return e.subtype === MCP_LEFT_OUT_SUBTYPE ? mcpLeftOutNode(e, provider, timestamp) : null;
}

const FOLDER_FILE_KINDS = ["settings", "instructions", "skills", "commands", "agents", "other"] as const;

/** The node for an `agentmux_mcp_left_out` frame, or `null` when it has no id, or names no server and says
 *  nothing of the folder's other files (the older form of the frame always names a server). */
function mcpLeftOutNode(e: Record<string, unknown>, provider: string, timestamp: number): CliNoticeNode | null {
    const eventId = str(e.event_id);
    const names = (v: unknown) => (Array.isArray(v) ? v.filter((n): n is string => typeof n === "string" && n.length > 0).slice(0, MOST_LEFT_OUT_NAMES) : []);
    const servers = names(e.names);
    const counted = typeof e.folder === "object" && e.folder !== null && !Array.isArray(e.folder) ? (e.folder as Record<string, unknown>) : null;
    if (!eventId || (servers.length === 0 && !counted)) return null;
    const count = (kind: string) => {
        const n = counted?.[kind];
        return typeof n === "number" && Number.isFinite(n) && n > 0 ? Math.floor(n) : 0;
    };
    return {
        type: "cli_notice",
        id: `mcp-left-out-${eventId}`,
        kind: "mcp_left_out",
        provider,
        servers,
        folderFiles: counted ? (Object.fromEntries(FOLDER_FILE_KINDS.map((kind) => [kind, count(kind)])) as CliNoticeNode["folderFiles"]) : undefined,
        serversWithNoPath: counted ? names(e.no_path) : undefined,
        blockId: str(e.block_id) ?? undefined,
        timestamp,
    };
}

/** What the row of a host agent in a folder a container agent can write says. A row from before the agent's
 *  settings, instructions and skills were kept to AgentMux's own (no `folderFiles`) names the servers alone. */
function mcpLeftOutText(node: CliNoticeNode): { label: string; detail: string | null; tone: CliNoticeTone } {
    const servers = node.servers ?? [];
    if (!node.folderFiles) {
        return {
            label: t("cliNotice.leftOut.serversNotStarted", { servers: t("cliNotice.leftOut.mcpServers", { count: servers.length }), names: servers.join(", ") }),
            detail: t("cliNotice.leftOut.serversDetail"),
            tone: "warn",
        };
    }
    const f = node.folderFiles;
    const parts = [
        servers.length > 0 ? `${t("cliNotice.leftOut.mcpServers", { count: servers.length })} (${servers.join(", ")})` : "",
        f.settings > 0 ? t("cliNotice.leftOut.settingsFiles", { count: f.settings }) : "",
        f.instructions > 0 ? t("cliNotice.leftOut.instructionFiles", { count: f.instructions }) : "",
        f.skills > 0 ? t("bundleImport.confirm.skills", { count: f.skills }) : "",
        f.commands > 0 ? t("cliNotice.leftOut.commands", { count: f.commands }) : "",
        f.agents > 0 ? t("cliNotice.leftOut.subagents", { count: f.agents }) : "",
        f.other > 0 ? t("cliNotice.leftOut.otherFiles", { count: f.other }) : "",
    ].filter((part) => part.length > 0);
    const noPath = node.serversWithNoPath ?? [];
    const detail = [
        t("cliNotice.leftOut.folderDetail"),
        noPath.length > 0 ? t("cliNotice.leftOut.noPath", { names: noPath.join(", ") }) : "",
        t("cliNotice.leftOut.loopOff"),
        t("cliNotice.leftOut.stillRuns"),
    ].filter((sentence) => sentence.length > 0);
    return {
        label: parts.length > 0 ? t("cliNotice.leftOut.notLoaded", { parts: parts.join(", ") }) : t("cliNotice.leftOut.nothingLoaded"),
        detail: detail.join(". "),
        tone: "warn",
    };
}

/** "Claude Code" for `claude`; the id itself for a provider the catalog doesn't know. */
function cliDisplayName(provider: string): string {
    return PROVIDERS[provider]?.displayName ?? provider;
}

type CliNoticeTone = "info" | "warn" | "error";

/** How long it took, in whole seconds (at least 1), or null when the frame doesn't say. */
function tookSeconds(node: CliNoticeNode): string | null {
    return node.seconds != null ? String(Math.max(1, Math.round(node.seconds))) : null;
}

/** What the row says: a short label, an optional detail line, and its tone. */
export function cliNoticeText(node: CliNoticeNode, appVersion?: string): { label: string; detail: string | null; tone: CliNoticeTone } {
    const name = cliDisplayName(node.provider);
    if (node.kind === "compaction_failed") {
        return { label: t("cliNotice.compactFailed", { name }), detail: node.error ?? null, tone: "error" };
    }
    if (node.kind === "gate_missing") {
        const detail = node.inContainer ? t("cliNotice.gateMissing.detailContainer") : t("cliNotice.gateMissing.detail");
        return { label: t("cliNotice.gateMissing.label"), detail, tone: "warn" };
    }
    if (node.kind === "mcp_health") return mcpHealthText(node);
    if (node.kind === "mcp_left_out") return mcpLeftOutText(node);
    if (node.kind === "container_start") return containerStartText(node);
    if (node.kind === "container_image") return containerImageText(node, appVersion);
    if (node.kind === "container_limit") return containerLimitText(node);
    if (node.kind === "container_caches") {
        return {
            label: t("cliNotice.caches.label", { size: formatBytes(node.cacheBytes ?? 0) }),
            detail: t("cliNotice.caches.detail"),
            tone: "warn",
        };
    }
    if (node.kind === "agent_ready") {
        const seconds = tookSeconds(node);
        const label = seconds ? t("cliNotice.ready.labelTook", { seconds }) : t("cliNotice.ready.label");
        return { label, detail: t("cliNotice.ready.detail", { name }), tone: "info" };
    }
    if (node.kind === "install") {
        switch (node.state) {
            case "installing":
                return { label: t("cliNotice.install.installing", { name, version: String(node.version) }), detail: t("cliNotice.install.startsAfter"), tone: "info" };
            case "installed": {
                const seconds = tookSeconds(node);
                const version = String(node.version);
                const label = seconds ? t("cliNotice.install.installedTook", { name, version, seconds }) : t("cliNotice.install.installed", { name, version });
                return { label, detail: null, tone: "info" };
            }
            default:
                return { label: t("cliNotice.install.failed", { name, version: String(node.version) }), detail: node.error ?? null, tone: "error" };
        }
    }
    const offPin = node.pinned != null && node.pinned !== node.to;
    return {
        label: t("cliNotice.updated.label", { name, from: String(node.from), to: String(node.to) }),
        detail: offPin ? t("cliNotice.updated.offPin", { pinned: String(node.pinned) }) : null,
        tone: offPin ? "warn" : "info",
    };
}

/** The container's agent image against this AgentMux's, one row per pane. */
function containerImageText(node: CliNoticeNode, appVersion?: string): { label: string; detail: string | null; tone: CliNoticeTone } {
    if (node.imageState === "auto_updated") {
        return {
            label: t("cliNotice.image.autoUpdated", { image: String(node.current) }),
            detail:
                node.running != null
                    ? t("cliNotice.image.wasOn", { image: node.running })
                    : t("cliNotice.image.wasOnOlder"),
            tone: "info",
        };
    }
    if (node.imageState === "updated") {
        return {
            label: t("cliNotice.image.removed"),
            detail: t("cliNotice.image.nextStarts", { image: String(node.current) }),
            tone: "info",
        };
    }
    return {
        label: node.running != null ? t("cliNotice.image.uses", { image: node.running }) : t("cliNotice.image.usesOlder"),
        // The row is kept in the conversation; the AgentMux that wrote it may be an older one than the one showing it.
        detail: t("cliNotice.image.runs", { version: appVersion || String(node.current) }),
        tone: "warn",
    };
}

/** A container's CPU and memory limits: a change, or a process stopped for going over memory. One row per event. */
function containerLimitText(node: CliNoticeNode): { label: string; detail: string | null; tone: CliNoticeTone } {
    const memory = node.memoryMb != null ? memoryText(node.memoryMb) : null;
    if (node.limitState === "oom") {
        return {
            label: memory
                ? t("cliNotice.limit.oomOf", { memory })
                : t("cliNotice.limit.oom"),
            detail: memory
                ? t("cliNotice.limit.reduce")
                : t("cliNotice.limit.dockerSmall"),
            tone: "warn",
        };
    }
    if (node.limitState === "failed") {
        return { label: t("cliNotice.limit.failed"), detail: node.error ?? null, tone: "error" };
    }
    const parts = [
        memory ? t("cliNotice.limit.memory", { memory }) : t("cliNotice.limit.memoryUnlimited"),
        node.cpus != null ? cpuText(node.cpus) : t("cliNotice.limit.cpusUnlimited"),
    ];
    const limits = parts.join(", ");
    const label = node.by ? t("cliNotice.limit.setBy", { limits, by: node.by }) : t("cliNotice.limit.limits", { limits });
    return { label, detail: null, tone: "info" };
}

/** A container agent's start-up, one row per start. */
function containerStartText(node: CliNoticeNode): { label: string; detail: string | null; tone: CliNoticeTone } {
    const rebuiltDetail = node.rebuilt ? t("cliNotice.start.rebuiltDetail") : null;
    switch (node.startState) {
        case "pulling": {
            const percent = node.percent != null ? String(Math.round(node.percent)) : null;
            return {
                label: percent != null ? t("cliNotice.start.downloadingPercent", { percent }) : t("cliNotice.start.downloading"),
                detail: rebuiltDetail ?? t("cliNotice.start.firstOnly"),
                tone: "info",
            };
        }
        case "starting": {
            const label = node.rebuilt ? t("cliNotice.start.rebuilding") : t("cliNotice.start.starting");
            return { label, detail: rebuiltDetail, tone: "info" };
        }
        case "ready": {
            const seconds = tookSeconds(node);
            if (node.rebuilt) {
                const label = seconds ? t("cliNotice.start.rebuiltTook", { seconds }) : t("cliNotice.start.rebuilt");
                return { label, detail: rebuiltDetail, tone: "warn" };
            }
            const label = seconds ? t("cliNotice.start.readyTook", { seconds }) : t("cliNotice.start.ready");
            return { label, detail: null, tone: "info" };
        }
        default:
            return { label: t("cliNotice.start.failed"), detail: node.error ?? null, tone: "error" };
    }
}

/** The repair of the agent's AgentMux MCP server, one row per episode. */
function mcpHealthText(node: CliNoticeNode): { label: string; detail: string | null; tone: CliNoticeTone } {
    const error = node.error ?? null;
    switch (node.mcpState) {
        case "healing":
            return {
                label:
                    (node.step ?? 1) > 2
                        ? t("cliNotice.mcp.repairing")
                        : t("cliNotice.mcp.reconnecting", { step: String(node.step ?? 1) }),
                detail: error,
                tone: "warn",
            };
        case "restarting":
            return {
                label: t("cliNotice.mcp.restarting"),
                detail: error,
                tone: "warn",
            };
        case "ok":
            return {
                label: t("cliNotice.mcp.ok"),
                detail: node.safeProfile ? t("cliNotice.mcp.safeProfile") : null,
                tone: "info",
            };
        default:
            return {
                label: t("cliNotice.mcp.gaveUp"),
                detail: [error, t("cliNotice.mcp.doctor")].filter(Boolean).join(". "),
                tone: "error",
            };
    }
}
