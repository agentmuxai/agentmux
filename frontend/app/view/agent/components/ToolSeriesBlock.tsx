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
import { For, Show, createSignal, type JSX } from "solid-js";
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

export function ToolSeriesBlock(props: ToolSeriesBlockProps): JSX.Element {
    const peek = useNodePeek();
    const [focused, setFocused] = createSignal(false);
    // A click focuses the line too, and the hover has shown the list already: only focus that came by keyboard opens it.
    let pressed = false;
    const series = () => props.node.series;
    const repeat = () => !!series().header;
    const latest = () => series().steps[series().steps.length - 1];
    const failed = () => series().steps.filter((s) => s.status === "failed").length;
    const running = () => series().steps.some((s) => s.status === "running");
    const heading = (): string | null => (series().header ? series().header.label : t("browserSeries.name"));
    /** The site of a Browser series, or the repeated call's range and argument. */
    const target = (): string | null => {
        const header = series().header;
        if (!header) return series().site;
        return [header.range, header.detail].filter((part): part is string => !!part).join(" ") || null;
    };
    const countText = () =>
        series().header
            ? t("toolRepeat.calls", { count: series().steps.length })
            : t("browserSeries.steps", { count: series().steps.length });
    const failedText = () =>
        series().header
            ? t("toolRepeat.failed", { count: failed() })
            : t("browserSeries.failed", { count: failed() });
    // A repeat group reads the same on every row, so its line names the state of the group rather than a step. A
    // failed group's "1 failed" already says it, so the state word is left out there: no second "failed" on the line.
    const stateText = (): string => {
        if (!repeat()) return stepText(latest());
        if (running()) return t("toolSeries.running");
        return failed() > 0 ? "" : t("swarm.background.done");
    };
    const stateClass = (): string =>
        repeat() ? (running() ? "running" : failed() > 0 ? "failed" : "success") : stepClass(latest());
    const label = () =>
        [heading(), target(), countText(), failed() > 0 ? failedText() : null, stateText()]
            .filter((part): part is string => !!part)
            .join(", ");

    return (
        <div
            class={clsx("tool-series", `tool-series--${series().attention ?? "none"}`, { "tool-series--repeat": repeat() })}
            data-tool-series={props.node.id}
        >
            <Button
                variant="row"
                ref={peek.setRowEl}
                class="tool-series-line"
                aria-expanded={props.node.open}
                aria-label={label()}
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
                <Show when={heading()}>
                    <span class="tool-series-name">{heading()}</span>
                </Show>
                <Show when={target()}>
                    <span class="tool-series-site tool-series-target">{target()}</span>
                </Show>
                {/* A repeat group shows the run's number, as a console repeat counter does; a Browser series names its steps. */}
                <span class="tool-series-count">{repeat() ? String(series().steps.length) : countText()}</span>
                <Show when={failed() > 0}>
                    <span class="tool-series-failed">{failedText()}</span>
                </Show>
                <Show when={stateText()}>
                    <span class={clsx("tool-series-latest", `tool-series-latest--${stateClass()}`)}>{stateText()}</span>
                </Show>
            </Button>
            <PeekOverlay show={peek.isPeeking() || focused()} rowEl={peek.rowEl} class="tool-series-peek">
                <ol class="tool-series-steps">
                    <For each={series().steps}>
                        {(step, i) => (
                            <li class={clsx("tool-series-step", `tool-series-step--${stepClass(step)}`)}>
                                <span class="tool-series-step-n">{i() + 1}</span>
                                <span class="tool-series-step-label">
                                    <Show when={!repeat()}>{step.label}</Show>
                                </span>
                                <span class="tool-series-step-state">{stepStateText(step)}</span>
                            </li>
                        )}
                    </For>
                </ol>
            </PeekOverlay>
        </div>
    );
}
