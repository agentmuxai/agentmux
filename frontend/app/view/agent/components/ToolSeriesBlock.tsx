// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one line for a series of Browser calls (virtualization/tool-series.ts): the Browser icon, the site, the
 * step count and the latest call with its state, which follows the series as it runs. Hovering or focusing the
 * line lists every step in order with its state, in the peek panel (it follows the pane's chrome zoom); a click
 * opens the series in place, the way a run of hidden rows opens. A failed step, or one waiting on the person,
 * shows on the line itself in its own colour. Props are read as `props.X`, never destructured.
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
    const latest = () => series().steps[series().steps.length - 1];
    const failed = () => series().steps.filter((s) => s.status === "failed").length;
    const stepCount = () => t("browserSeries.steps", { count: series().steps.length });
    const label = () =>
        [t("browserSeries.name"), series().site, stepCount(), stepText(latest())].filter((part): part is string => !!part).join(", ");

    return (
        <div
            class={clsx("tool-series", `tool-series--${series().attention ?? "none"}`)}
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
                    <UiIcon name="globe" />
                </span>
                <span class="tool-series-name">{t("browserSeries.name")}</span>
                <Show when={series().site}>
                    <span class="tool-series-site">{series().site}</span>
                </Show>
                <span class="tool-series-count">{stepCount()}</span>
                <Show when={failed() > 0}>
                    <span class="tool-series-failed">{t("browserSeries.failed", { count: failed() })}</span>
                </Show>
                <span class={clsx("tool-series-latest", `tool-series-latest--${stepClass(latest())}`)}>
                    {stepText(latest())}
                </span>
            </Button>
            <PeekOverlay show={peek.isPeeking() || focused()} rowEl={peek.rowEl} class="tool-series-peek">
                <ol class="tool-series-steps">
                    <For each={series().steps}>
                        {(step, i) => (
                            <li class={clsx("tool-series-step", `tool-series-step--${stepClass(step)}`)}>
                                <span class="tool-series-step-n">{i() + 1}</span>
                                <span class="tool-series-step-label">{step.label}</span>
                                <span class="tool-series-step-state">{stepStateText(step)}</span>
                            </li>
                        )}
                    </For>
                </ol>
            </PeekOverlay>
        </div>
    );
}
