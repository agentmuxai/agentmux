// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentShellInfoPanel — one line at the top of the Shell drawer answering the
 * two questions the drawer itself can't: *what is this shell?* and *what has
 * the agent left running on this machine?*
 *
 * Takes the slot `AgentControlBar` used to occupy with session-lifecycle UI
 * (moved out in #3435). See
 * `docs/specs/SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19.md` §4.
 *
 * Deliberately one row: the terminal below it is the point of the drawer, and
 * this must not eat its height. The process table (§4.2) expands from here in
 * a later phase.
 *
 * Nothing here is a liveness signal — the counts come from the per-block
 * tracker (`confidence`: high on Windows and on Linux with a delegated
 * cgroup, best effort on macOS and other Linux); where there is none the
 * shell half still works, since it comes from `controllerstatus`.
 */

import { t } from "@/app/i18n/i18n";
import { createEffect, createMemo, createSignal, onCleanup, Show, type JSX } from "solid-js";

import * as MOS from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { formatBytes } from "@/util/format-bytes";

import { useTrackedProcesses } from "../hooks/useTrackedProcesses";
import { tip } from "@/app/element/tip";

interface AgentShellInfoPanelProps {
    /** The agent pane's own block — what the agent started lives here. */
    blockId: string;
    /** The drawer shell's sub-block; undefined until the shell is created. */
    shellSubBlockId?: string;
    /** The directory the shell was started in (`cmd:cwd`). */
    cwd?: string;
}

/**
 * How often the line re-reads uptime and memory. Uptime is minute-grained, so
 * this only needs to be well under a minute; memory tolerates the same lag.
 */
const REFRESH_MS = 15_000;

/** `312 MB`, `1.2 GB`, `—` for 0/unknown. */
const formatRss = (n: number): string => (n ? formatBytes(n) : "—");

/** `12m`, `3h 04m`, `2d 4h` — uptime, coarse on purpose. */
function formatUptime(ms: number): string {
    const m = Math.floor(ms / 60_000);
    if (m < 1) return "just started";
    if (m < 60) return `${m}m`;
    const h = Math.floor(m / 60);
    if (h < 24) return `${h}h ${String(m % 60).padStart(2, "0")}m`;
    return `${Math.floor(h / 24)}d ${h % 24}h`;
}

/** Keeps the tail: `…\agentmux-main-fresh\frontend`. */
function shortenPath(p: string, max = 34): string {
    if (p.length <= max) return p;
    return `…${p.slice(-(max - 1))}`;
}

/** Executable name from a full image path, without the `.exe`. */
function imageName(command: string): string {
    const base = command.split(/[\\/]/).pop() ?? command;
    return base.replace(/\.exe$/i, "");
}

/** Hover text listing what's running, until the expandable table (§4.2) lands. */
function procTitle(procs: { command: string; pid: number }[]): string {
    return procs.map((p) => `${imageName(p.command)} (${p.pid})`).join("\n");
}

export const AgentShellInfoPanel = (props: AgentShellInfoPanelProps): JSX.Element => {
    const [status, setStatus] = createSignal<string>("init");
    const [exitCode, setExitCode] = createSignal<number>(0);
    const [pid, setPid] = createSignal<number | undefined>(undefined);
    const [name, setName] = createSignal<string>("");
    const [spawnTs, setSpawnTs] = createSignal<number | undefined>(undefined);
    // Re-read on a slow tick so uptime advances without a status event.
    const [now, setNow] = createSignal(Date.now());

    const agentProcs = useTrackedProcesses(() => props.blockId);
    const shellProcs = useTrackedProcesses(() => props.shellSubBlockId);

    createEffect(() => {
        const id = props.shellSubBlockId;
        if (!id) return;
        // `controllerstatus` is published with `persist: 1`, so subscribing
        // replays the shell's current status immediately — this panel is
        // correct on a drawer reopen without waiting for the next change.
        const unsub = onMuxEvent(WpsEvent.ControllerStatus, (data) => {
                if (typeof data.shellprocstatus === "string") setStatus(data.shellprocstatus);
                setExitCode(typeof data.shellprocexitcode === "number" ? data.shellprocexitcode : 0);
                if (typeof data.shellprocpid === "number") setPid(data.shellprocpid);
                if (typeof data.shellprocname === "string" && data.shellprocname) setName(data.shellprocname);
                if (typeof data.spawn_ts_ms === "number") setSpawnTs(data.spawn_ts_ms);
            }, MOS.makeORef("block", id));
        onCleanup(() => unsub());
    });

    // One tick drives both the uptime text and the memory figures. The
    // backend's poller emits add/exit deltas only — never an RSS update for a
    // pid it already reported — so without re-fetching the snapshot, memory
    // would stay frozen at whatever a process used the moment it started, and
    // a dev server that grows to a gigabyte would still read as its first few
    // megabytes (ReAgent P1 on #3436). This panel only exists while the
    // drawer is open, so the cost is one RPC per open drawer per tick.
    createEffect(() => {
        const t = setInterval(() => {
            setNow(Date.now());
            agentProcs.refresh();
            shellProcs.refresh();
        }, REFRESH_MS);
        onCleanup(() => clearInterval(t));
    });

    const running = () => status() === "running";
    const failed = () => status() === "done" && exitCode() !== 0;

    // Reported by the controller, not the tracker: the tracker omits each
    // block's root process, and here the root IS the shell.
    const shellName = createMemo(() => name() || "shell");

    const uptime = createMemo(() => {
        const ts = spawnTs();
        if (!ts || !running()) return null;
        return formatUptime(Math.max(0, now() - ts));
    });

    const totalRss = createMemo(() => agentProcs.list().reduce((sum, p) => sum + (p.rss_bytes || 0), 0));

    return (
        <div class="agent-shell-info">
            <div class="agent-shell-info-shell">
                <span
                    class="agent-shell-info-dot"
                    classList={{
                        "agent-shell-info-dot--running": running(),
                        "agent-shell-info-dot--failed": failed(),
                    }}
                    aria-hidden="true"
                />
                <span class="agent-shell-info-name">{shellName()}</span>
                <Show when={pid() != null}>
                    <span class="agent-shell-info-pid">{t("agentShellInfo.pid", { pid: String(pid()) })}</span>
                </Show>
                <Show when={failed()}>
                    <span class="agent-shell-info-exit">{t("agentShellInfo.exited", { code: String(exitCode()) })}</span>
                </Show>
                <Show when={uptime()}>
                    <span class="agent-shell-info-uptime">{uptime()}</span>
                </Show>
                <Show when={props.cwd}>
                    <span class="agent-shell-info-cwd" {...tip(t("agentShellInfo.startedIn", { cwd: props.cwd! }))}>
                        {shortenPath(props.cwd!)}
                    </span>
                </Show>
            </div>

            <div class="agent-shell-info-procs">
                <Show
                    when={agentProcs.confidence() !== "none"}
                    fallback={
                        <span class="agent-shell-info-muted" {...tip(t("agentShellInfo.untrackedTip"))}>
                            {t("agentShellInfo.untracked")}
                        </span>
                    }
                >
                    <Show when={agentProcs.list().length > 0}>
                        <span
                            class="agent-shell-info-count"
                            {...tip(
                                (agentProcs.confidence() === "best_effort"
                                    ? `${t("agentShellInfo.bestEffortTip")}\n`
                                    : "") + procTitle(agentProcs.list())
                            )}
                        >
                            {agentProcs.confidence() === "best_effort" ? "≈" : ""}
                            {t("agentShellInfo.startedByAgent", { count: agentProcs.list().length })}
                        </span>
                        <Show when={totalRss() > 0}>
                            <span class="agent-shell-info-rss">{formatRss(totalRss())}</span>
                        </Show>
                    </Show>
                    {/* Kept separate from the agent's own: these outlive the
                        drawer (closing it is a view toggle, never a kill), so
                        a backgrounded job here is exactly what scrolls out of
                        the terminal and gets forgotten. */}
                    <Show when={shellProcs.list().length > 0}>
                        <span class="agent-shell-info-count" {...tip(procTitle(shellProcs.list()))}>
                            {t("agentShellInfo.fromShell", { count: shellProcs.list().length })}
                        </span>
                    </Show>
                </Show>
            </div>
        </div>
    );
};

AgentShellInfoPanel.displayName = "AgentShellInfoPanel";
