// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one line standing for calls folded by virtualization/tool-series.ts. A series of Browser calls shows
 * the Browser icon, the site, the step count and the latest call with its state, which follows the series as
 * it runs. A repeat group (two or more calls that read the same on the line) shows the repeated call's own
 * header and a count, with the state of the group. Hovering or focusing the line lists every step in order
 * with its state, in the peek panel (it follows the pane's chrome zoom); a click opens the run in place, the
 * way a run of hidden rows opens, and each row it reveals stays its own expandable ToolBlock. A failed step,
 * or one waiting on the person, shows on the line itself in its own colour. Props are read as `props.X`, never
 * destructured.
 */

import { Button } from "@/app/element/ui/Button";
import { UiIcon } from "@/app/element/ui/shared";
import { t } from "@/app/i18n/i18n";
import clsx from "clsx";
import { For, Show, createSignal, type Accessor, type JSX } from "solid-js";
import { TOOL_STATUS } from "../../../agent-model/tool-status";
import type { HiddenRunNode, ToolSeries, ToolSeriesStep } from "../../../agent-model/types";
import { useNodePeek } from "../hooks/useNodePeek";
import { stepStateText } from "../virtualization/tool-series";
import { PeekOverlay } from "./PeekOverlay";
import "./ToolSeriesBlock.scss";

interface ToolSeriesBlockProps {
    node: HiddenRunNode & { series: ToolSeries };
    onToggle: () => void;
}

const stepClass = (step: ToolSeriesStep): string => (step.waiting ? "waiting" : step.status);

/** "click · e12 · running…": a step as the line and the list say it. */
const stepText = (step: ToolSeriesStep): string => `${step.label} · ${stepStateText(step)}`;

/** Everything the line says, in one piece: the same words the row and its assistive-tech label use. */
interface SeriesLine {
    /** The series is a repeat group, not a Browser series. */
    repeat: boolean;
    /** The tool or series name; null when the icon and target already say it. */
    heading: string | null;
    /** The site of a Browser series, or the repeated call's range and argument. */
    target: string | null;
    /** The count as the line shows it: "3 steps", or just the number for a repeat group's badge. */
    count: string;
    /** The count as it is read out: "3 steps" or "5 calls". */
    countLabel: string;
    /** "2 failed"; null when nothing failed. */
    failed: string | null;
    /** The group's state, or the latest Browser step with its state; "" where a failure already says it. */
    state: string;
    stateClass: string;
    /** A repeat group's status as a font glyph, so it takes the theme colour; null when done or a Browser series. */
    statusIcon: string | null;
    /** The row's accessible label. */
    label: string;
}

/** The status glyph of a repeat group in its state, as the tool rows draw it (agent-model/tool-status.ts). */
function repeatStatusIcon(stateClass: string): string | null {
    switch (stateClass) {
        case "running":
            return TOOL_STATUS.running.icon;
        case "waiting":
            return TOOL_STATUS.pending_approval.icon;
        case "failed":
            return TOOL_STATUS.failed.icon;
        case "denied":
            return TOOL_STATUS.denied.icon;
        case "canceled":
            return TOOL_STATUS.canceled.icon;
        default:
            return null;
    }
}

/** The state of a repeat group: what happened to its calls, not just whether the last one finished. */
function repeatState(steps: ToolSeriesStep[]): Pick<SeriesLine, "state" | "stateClass"> {
    const any = (status: ToolSeriesStep["status"]) => steps.some((step) => step.status === status);
    if (any("running")) return { state: t("toolSeries.running"), stateClass: "running" };
    // A call the provider gated never folds, but a group that somehow holds one must not read as finished.
    if (any("pending_approval") || any("awaiting_answer")) return { state: t("toolSeries.waiting"), stateClass: "waiting" };
    // A refused or interrupted call did not complete: the line says so, as the hover list does, rather than "done".
    if (any("denied")) return { state: t("toolSeries.denied"), stateClass: "denied" };
    if (any("canceled")) return { state: t("swarm.background.stopped"), stateClass: "canceled" };
    // A failed call's "N failed" already says it, so the state word is left out there: no second "failed" on the line.
    if (any("failed")) return { state: "", stateClass: "failed" };
    return { state: t("swarm.background.done"), stateClass: "success" };
}

function seriesLine(series: ToolSeries): SeriesLine {
    const repeat = !!series.header;
    const latest = series.steps[series.steps.length - 1];
    const failed = series.steps.filter((s) => s.status === "failed").length;
    const heading = series.header ? series.header.label : t("browserSeries.name");
    const target = series.header
        ? [series.header.range, series.header.detail].filter((part): part is string => !!part).join(" ") || null
        : series.site;
    const countText = t("browserSeries.steps", { count: series.steps.length });
    const countLabel = repeat ? t("toolRepeat.calls", { count: series.steps.length }) : countText;
    const count = repeat ? String(series.steps.length) : countText;
    const failedText =
        failed > 0
            ? repeat
                ? t("toolRepeat.failed", { count: failed })
                : t("browserSeries.failed", { count: failed })
            : null;
    // A repeat group reads the same on every row, so its line names the state of the group rather than a step.
    const group = repeat ? repeatState(series.steps) : null;
    const state = group ? group.state : stepText(latest);
    const stateClass = group ? group.stateClass : stepClass(latest);
    const statusIcon = group ? repeatStatusIcon(group.stateClass) : null;
    const label = [heading, target, countLabel, failedText, state]
        .filter((part): part is string => !!part)
        .join(", ");
    return { repeat, heading, target, count, countLabel, failed: failedText, state, stateClass, statusIcon, label };
}

/** The hover/focus list: every step in order with its state; a repeat group's calls all read the same, so their labels are left out. */
function SeriesPeek(props: {
    series: ToolSeries;
    repeat: boolean;
    show: boolean;
    rowEl: Accessor<HTMLElement | undefined>;
}): JSX.Element {
    return (
        <PeekOverlay show={props.show} rowEl={props.rowEl} class="tool-series-peek">
            <ol class="tool-series-steps">
                <For each={props.series.steps}>
                    {(step, i) => (
                        <li class={clsx("tool-series-step", `tool-series-step--${stepClass(step)}`)}>
                            <span class="tool-series-step-n">{i() + 1}</span>
                            <span class="tool-series-step-label">
                                <Show when={!props.repeat}>{step.label}</Show>
                            </span>
                            <span class="tool-series-step-state">{stepStateText(step)}</span>
                        </li>
                    )}
                </For>
            </ol>
        </PeekOverlay>
    );
}

export function ToolSeriesBlock(props: ToolSeriesBlockProps): JSX.Element {
    const peek = useNodePeek();
    const [focused, setFocused] = createSignal(false);
    // A click focuses the line too, and the hover has shown the list already: only focus that came by keyboard opens it.
    let pressed = false;
    const series = () => props.node.series;
    const line = () => seriesLine(series());

    return (
        <div
            class={clsx("tool-series", `tool-series--${series().attention ?? "none"}`, { "tool-series--repeat": line().repeat })}
            data-tool-series={props.node.id}
        >
            <Button
                variant="row"
                ref={peek.setRowEl}
                class="tool-series-line"
                aria-expanded={props.node.open}
                aria-label={line().label}
                onClick={props.onToggle}
                onMouseEnter={peek.handlePeekEnter}
                onMouseLeave={peek.handlePeekLeave}
                onMouseDown={() => (pressed = true)}
                onFocus={() => {
                    setFocused(!pressed);
                    pressed = false;
                }}
                onBlur={() => setFocused(false)}
            >
                <span class="tool-series-chevron">
                    <UiIcon name={props.node.open ? "chevron-down" : "chevron-right"} />
                </span>
                <span class="tool-series-icon">
                    <Show when={series().header?.icon} fallback={<UiIcon name="globe" />}>
                        {(icon) => icon()}
                    </Show>
                </span>
                <Show when={line().heading}>
                    <span class="tool-series-name">{line().heading}</span>
                </Show>
                <Show when={line().target}>
                    <span class="tool-series-site tool-series-target">{line().target}</span>
                </Show>
                {/* A repeat group shows the run's number, as a console repeat counter does; a Browser series names its steps. */}
                <span class="tool-series-count">{line().count}</span>
                {/* The group's status as a glyph, not the tool's emoji: an emoji ignores the theme's error colour. */}
                <Show when={line().statusIcon}>
                    <span
                        class={clsx("tool-series-status", `tool-series-status--${line().stateClass}`)}
                        aria-hidden="true"
                    >
                        {line().statusIcon}
                    </span>
                </Show>
                <Show when={line().failed}>
                    <span class="tool-series-failed">{line().failed}</span>
                </Show>
                <Show when={line().state}>
                    <span class={clsx("tool-series-latest", `tool-series-latest--${line().stateClass}`)}>{line().state}</span>
                </Show>
            </Button>
            <SeriesPeek series={series()} repeat={line().repeat} show={peek.isPeeking() || focused()} rowEl={peek.rowEl} />
        </div>
    );
}
