// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sysinfo's one control row, the same in the simple and the Advanced views: a
 * button per view to switch in one click, the window (1 to 15 minutes), and on
 * the right an eye that shows or hides those two sets (hidden until chosen),
 * pause, and a table of the figures instead of the charts. The row floats over
 * the top of the pane, so showing or hiding the buttons never moves the charts
 * or their figures. The right-hand buttons sit flush in the pane's top-right
 * corner, in their own grid column, so they stay on the first line however
 * narrow the pane gets. As the pane narrows, the view and window buttons wrap
 * onto further lines inside their column, and a set of buttons wider than the
 * column wraps within itself. In the table view the row is in the normal flow
 * instead, so the table starts below it, however many lines it wraps to.
 */

import type { JSX } from "solid-js";
import { createEffect, on, onCleanup, onMount, Show, useContext } from "solid-js";

import { IconButton, SegmentedControl } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";

import { windowChoices } from "./sysinfo-overview-data";
import { SysinfoZoomContext } from "./sysinfo-zoom";

export type SysinfoBarProps = {
    /** The views this mode offers, the one shown, and a way to change it. */
    views: readonly { value: string; label: string }[];
    view: string;
    onView: (view: string) => void;
    /** The window shown now, in seconds, and a way to change it. */
    windowSecs: number;
    intervalSecs: number;
    onWindow: (secs: number) => void;
    paused: boolean;
    onPause: (paused: boolean) => void;
    /** Whether the view and window buttons are shown, and a way to change that. */
    controls: boolean;
    onControls: (shown: boolean) => void;
    /** The figures as a table instead of the charts. */
    table: boolean;
    onTable: (table: boolean) => void;
    /** The action buttons' on-screen width, so the charts' titles can keep clear of them. */
    onActionsWidth?: (width: number) => void;
};

export function SysinfoBar(props: SysinfoBarProps): JSX.Element {
    let actions!: HTMLDivElement;
    // On-screen width (the row is zoomed), not the element's own CSS width.
    const report = () => props.onActionsWidth?.(Math.ceil(actions.getBoundingClientRect().width));
    // A change of the pane's zoom doesn't resize the element (the observer below reports its CSS size), so
    // it is measured again by hand: otherwise the titles keep the width the buttons had at the old zoom.
    const zoom = useContext(SysinfoZoomContext);
    createEffect(on(zoom, () => actions && report(), { defer: true }));
    onMount(() => {
        report();
        if (typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver(report);
        observer.observe(actions);
        onCleanup(() => observer.disconnect());
    });
    return (
        <div class="sysinfo-bar" classList={{ "sysinfo-bar--in-flow": props.table }}>
            <Show when={props.controls}>
                <div class="sysinfo-bar-selectors">
                    <SegmentedControl
                        ariaLabel={t("sysinfo.bar.view")}
                        density="compact"
                        options={props.views.map((v) => ({ value: v.value, label: v.label }))}
                        value={props.view}
                        onChange={(v) => props.onView(v)}
                    />
                    <SegmentedControl
                        ariaLabel={t("sysinfo.bar.window")}
                        density="compact"
                        options={windowChoices(props.intervalSecs, props.windowSecs).map((c) => ({
                            value: String(c.secs),
                            label: c.label,
                        }))}
                        value={String(props.windowSecs)}
                        onChange={(v) => props.onWindow(Number(v))}
                    />
                </div>
            </Show>
            <div class="sysinfo-bar-actions" ref={actions}>
                <Show when={props.paused}>
                    <span class="sysinfo-bar-paused">{t("sysinfo.bar.paused")}</span>
                </Show>
                <IconButton
                    icon={props.controls ? "eye" : "eye-slash"}
                    density="compact"
                    label={props.controls ? t("sysinfo.bar.hideViews") : t("sysinfo.bar.showViews")}
                    pressed={props.controls}
                    onClick={() => props.onControls(!props.controls)}
                />
                <IconButton
                    icon={props.paused ? "play" : "pause"}
                    density="compact"
                    label={props.paused ? t("sysinfo.bar.resume") : t("sysinfo.bar.pause")}
                    pressed={props.paused}
                    onClick={() => props.onPause(!props.paused)}
                />
                <IconButton
                    icon="table"
                    density="compact"
                    label={props.table ? t("sysinfo.bar.showCharts") : t("sysinfo.bar.showTable")}
                    pressed={props.table}
                    onClick={() => props.onTable(!props.table)}
                />
            </div>
        </div>
    );
}
