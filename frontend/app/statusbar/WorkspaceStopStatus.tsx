// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { clockTime, countdown, startWorkspaceStop, workspaceStop } from "@/app/store/workspace-stop";
import { keepRunning, stopNow, type StopActionResult } from "@/app/store/workspace-stop-actions";
import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { StatusChip } from "./StatusChip";

const POPOVER_WIDTH = 300;
type WorkspaceStopValue = NonNullable<ReturnType<typeof workspaceStop>>;

const WorkHoldStatus = (props: { stop: () => WorkspaceStopValue }): JSX.Element => (
    <div class="status-bar-item status-work-hold" data-tip={props.stop().reason} aria-label={props.stop().reason}>
        <i class="fa-solid fa-hourglass-half status-icon" />
        <span class="status-work-hold-long">{props.stop().reason}</span>
        <span class="status-work-hold-short">{t("workspaceStop.shortWork")}</span>
    </div>
);

const CountdownStopStatus = (props: { stop: () => WorkspaceStopValue }): JSX.Element => {
    const [now, setNow] = createSignal(Date.now());
    onMount(() => {
        const timer = setInterval(() => setNow(Date.now()), 1000);
        onCleanup(() => clearInterval(timer));
    });
    const [open, setOpen] = createSignal(false);
    const [problem, setProblem] = createSignal("");
    let chip: HTMLButtonElement | undefined;
    let actions: HTMLDivElement | undefined;

    const tip = () => t("workspaceStop.tip", { time: clockTime(props.stop().stopAtMs), reason: props.stop().reason });
    const toggle = () => {
        setProblem("");
        setOpen(!open());
    };
    const choose = async (action: () => Promise<StopActionResult>) => {
        setProblem("");
        const r = await action();
        if (r.ok) setOpen(false);
        else setProblem(r.message ?? "");
    };

    return (
        <>
            <StatusChip
                ref={(el) => {
                    chip = el;
                }}
                data-tip={tip()}
                aria-label={tip()}
                aria-haspopup="dialog"
                aria-expanded={open()}
                onClick={toggle}
            >
                <i class="fa-solid fa-power-off status-icon" style={{ color: "var(--warning-text-color)" }} />
                <span style={{ color: "var(--warning-text-color)" }}>
                    {t("workspaceStop.chip", { left: countdown(props.stop().stopAtMs, now()) })}
                </span>
            </StatusChip>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={chip}
                    placement="top-end"
                    fitHeight
                    operatorOnly
                    onDismiss={(reason) => {
                        setOpen(false);
                        if (reason === "escape") chip?.focus();
                    }}
                    onShown={() => actions?.querySelector("button")?.focus()}
                    class="status-bar-popover"
                    role="dialog"
                    aria-label={t("workspaceStop.open")}
                    style={{ width: `${POPOVER_WIDTH}px` }}
                >
                    <p>{tip()}</p>
                    <Show when={problem()}>
                        <div style={{ margin: "var(--space-2) 0" }}>
                            <Notice tone="danger">{problem()}</Notice>
                        </div>
                    </Show>
                    <div
                        class="status-bar-popover-row"
                        ref={(el) => {
                            actions = el;
                        }}
                    >
                        <Button tone="accent" onClick={() => choose(keepRunning)}>
                            {t("workspaceStop.keep")}
                        </Button>
                        <Button tone="danger" onClick={() => choose(stopNow)}>
                            {t("workspaceStop.stopNow")}
                        </Button>
                    </div>
                </AnchoredPopover>
            </Show>
        </>
    );
};

/**
 * A hosted workspace is going to stop: how long is left and why, so nobody is surprised by it
 * (the workspaces-in-the-Console spec, sections 6.3 and 6.4). Only AgentMux Web has a host to tell
 * srv, so a desktop never shows it. The data is saved when it stops, and the workspace is started again from the Console.
 * Clicking it opens a panel with the two choices the spec names: Keep running, which cancels the stop, and Stop now, which ends
 * the wait. Either is one request to the workspace's own server; when the stop is gone the chip and the panel go with it.
 */
const WorkspaceStopStatus = (): JSX.Element => {
    onMount(startWorkspaceStop);
    return (
        <Show when={workspaceStop()}>
            {(stop) => {
                return (
                    <Show when={stop().work} fallback={<CountdownStopStatus stop={stop} />}>
                        <WorkHoldStatus stop={stop} />
                    </Show>
                );
            }}
        </Show>
    );
};

WorkspaceStopStatus.displayName = "WorkspaceStopStatus";

export { WorkspaceStopStatus };
