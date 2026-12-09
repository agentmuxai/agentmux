// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one line standing for a run of rows the pane's view hides (virtualization/verbosity.ts): what
 * is in it ("12 tool calls, 3 thoughts"), a warning part when tool calls failed, and a click that
 * opens the run in place. The open state is the run's pin, kept with the pane like other pins.
 */

import { Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui/Button";
import { t } from "@/app/i18n/i18n";
import type { HiddenRunNode, ToolSeries } from "../../../agent-model/types";
import { hiddenRunLabel } from "../virtualization/verbosity";
import "./HiddenRunBlock.scss";
import { ToolSeriesBlock } from "./ToolSeriesBlock";

interface HiddenRunBlockProps {
    node: HiddenRunNode;
    onToggle: () => void;
}

/** A run that is a series of Browser calls (virtualization/tool-series.ts) is drawn as its own live line. */
export const HiddenRunBlock = (props: HiddenRunBlockProps): JSX.Element => (
    <Show when={props.node.series} fallback={<HiddenRows node={props.node} onToggle={props.onToggle} />}>
        {/* Not the callback's value: the node changes with every step, and the line must follow it. */}
        <ToolSeriesBlock node={props.node as HiddenRunNode & { series: ToolSeries }} onToggle={props.onToggle} />
    </Show>
);

const HiddenRows = (props: HiddenRunBlockProps): JSX.Element => (
    <div class="hidden-run" data-hidden-run={props.node.id}>
        <Button
            variant="link"
            icon={props.node.open ? "chevron-down" : "chevron-right"}
            aria-expanded={props.node.open}
            onClick={props.onToggle}
        >
            {hiddenRunLabel(props.node.counts)}
            <Show when={props.node.failed > 0}>
                <span class="hidden-run-failed">{t("hiddenRun.failed", { n: String(props.node.failed) })}</span>
            </Show>
            {props.node.open ? "" : ` ${t("hiddenRun.hidden")}`}
        </Button>
    </div>
);
