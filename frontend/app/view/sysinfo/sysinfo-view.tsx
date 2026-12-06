// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { windowResizing } from "@/app/platform/window-resize";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { holdPaneContent, trackPaneContent } from "@/app/store/pane-content-holds";
import { paneZoom } from "@/app/store/pane-zoom-local";
import clsx from "clsx";
import type { JSX } from "solid-js";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";

import { SysinfoBar } from "./sysinfo-bar";
import type { SysinfoViewModel } from "./sysinfo-model";
import { MeasureTable, Overview } from "./sysinfo-overview";
import { type AreaChoice, FOCUS_CHOICES } from "./sysinfo-overview-data";
import { inTopRow, sharesPercentRange, showsTimeAxis, showsYLabels } from "./sysinfo-layout";
import { SingleLinePlot } from "./sysinfo-plot-lazy";
import { createStallWatch } from "./sysinfo-stall";
import { SysinfoZoomContext } from "./sysinfo-zoom";
import { AreaPlotType, type DataItem, SIMPLE_VIEWS } from "./sysinfo-types";
import { convertTimeSeriesToDataItem } from "./sysinfo-util";

type SysinfoViewProps = {
    blockId: string;
    model: SysinfoViewModel;
};

function SysinfoView(props: SysinfoViewProps): JSX.Element {
    const { model, blockId } = props;
    // The chart is empty until its history arrives: hold the pane until then
    // (pane-content-holds.ts).
    onCleanup(trackPaneContent(blockId));
    onCleanup(() => model.dispose());
    const releaseContent = holdPaneContent(blockId);
    onCleanup(releaseContent);
    createEffect(() => {
        if (!model.loadingAtom()) releaseContent();
    });
    const connName = createMemo(() => model.connection());
    const connStatus = createMemo(() => model.connStatus());

    let lastConnName = connName();

    // Reload data when connection changes
    createEffect(() => {
        const cs = connStatus();
        const cn = connName();
        if (cs?.status != "connected") return;
        if (lastConnName !== cn) {
            lastConnName = cn;
            model.loadInitialData();
        }
    });

    // Subscribe to sysinfo events — hand every sample to the reducer.
    // The reducer joins a short gap between two real samples and breaks the
    // series at a long one. No gap-triggered reload here: that caused
    // the chart to blank under load and created a drop/reload feedback loop.
    // Only while the pane is on screen: a pane in a background tab or a hidden
    // window takes no samples and draws nothing.
    createEffect(() => {
        const cn = connName();
        if (!model.visible()) return;
        const unsubFn = onMuxEvent(
            WpsEvent.SysInfo,
            (data) => {
                model.lastSampleAt = performance.now();
                if (model.loadingAtom()) return;
                const dataItem = convertTimeSeriesToDataItem(data);
                if (dataItem == null) return;
                model.appendData(dataItem);
            },
            cn
        );
        onCleanup(() => unsubFn());
    });

    // Shown again: read what it missed while hidden from srv's history.
    createEffect(
        on(
            model.visible,
            (visible, wasVisible) => {
                if (visible && wasVisible === false) void model.loadInitialData();
            },
            { defer: true }
        )
    );

    // Keep the chart visible while a reload is in flight — the reducer holds
    // the previous data until resetData() replaces it with fresh history.
    return (
        <Show when={connStatus()?.status == "connected"}>
            <SysinfoViewInner blockId={blockId} model={model} />
        </Show>
    );
}

// How often the charts take new samples. They used to rebuild an SVG each
// time, which at 1 Hz cost ~13% sustained GPU process CPU, so this was 2 s.
// uPlot redraws its canvas instead (sysinfo-plot.tsx), so the charts follow
// the default 1 Hz sampling.
const CHART_UPDATE_INTERVAL_MS = 1000;

/**
 * The samples the charts draw: the model's, taken on a timer (CHART_UPDATE_INTERVAL_MS)
 * rather than on every event, so a burst (a backfill, a resumed lane) is one redraw, not many.
 * The setter is for taking them at once.
 */
function createChartSamples(model: SysinfoViewModel, paused: () => boolean) {
    const [plotData, setPlotData] = createSignal(model.dataAtom());
    onMount(() => {
        // Skipped while the window is being resized: rebuilding the chart reads
        // layout, which mid-resize forced the frame's whole layout early
        // (ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md §2.3). The next tick
        // after the resize catches up.
        // A chart held back for 10 s writes a `[sysinfo]` line naming why (sysinfo-stall.ts, #49327).
        const watchStall = createStallWatch(console.warn, () => performance.now());
        const id = setInterval(() => {
            const resizing = windowResizing();
            if (!resizing && !paused() && model.visible()) setPlotData(model.dataAtom());
            watchStall({
                resizing,
                paused: paused(),
                visible: model.visible(),
                loading: model.loadingAtom(),
                pageVisible: document.visibilityState,
                sampleAgeMs: model.lastSampleAt == null ? null : performance.now() - model.lastSampleAt,
            });
        }, CHART_UPDATE_INTERVAL_MS);
        onCleanup(() => clearInterval(id));
    });
    // Take the samples at once when a load (first, or after a reconnect)
    // finishes, rather than at the next tick: a pane that mounted before its
    // history arrived would otherwise sit empty for up to a whole
    // CHART_UPDATE_INTERVAL_MS. Only `loadingAtom` is tracked; tracking
    // `dataAtom` too would take every sample as it comes and undo the timer.
    createEffect(
        on(
            () => model.loadingAtom(),
            (loading) => {
                if (!loading) setPlotData(model.dataAtom());
            }
        )
    );
    return [plotData, setPlotData] as const;
}

/** How the simple views' charts are laid out: their metrics, and the columns they fall into. */
function createGridLayout(model: SysinfoViewModel) {
    const yvals = createMemo(() => model.metrics());

    // The "CPU + Mem + Net" plot type stacks as a single column of 3
    // full-width rows instead of falling into the 2-column grid below: at 2
    // columns, 3 panels wrap to a 2+1 layout that leaves the second row
    // half empty. Keyed off the plot type itself, NOT `yvals().length === 3`
    // (reagentx P2 on PR #2638) — "All CPU" also produces exactly 3 panels
    // on any machine with exactly 3 detected cores, which would otherwise
    // incorrectly force that view into the single-column layout meant only
    // for this one plot type.
    const cols1 = createMemo(() => model.plotTypeSelectedAtom() === "CPU + Mem + Net");
    const cols2 = createMemo(() => yvals().length > 2 && !cols1());
    const columns = () => (cols2() ? 2 : 1);
    // Where each chart's text goes (sysinfo-layout.ts): time labels on the bottom
    // row only, y labels on the left column only when every chart shares 0–100%,
    // and the plots run to both edges, so they line up without a shared axis.
    const sameRange = createMemo(() => sharesPercentRange(yvals()));
    return { yvals, cols1, cols2, columns, sameRange };
}

type GridLayout = ReturnType<typeof createGridLayout>;

type SimpleGridProps = {
    model: SysinfoViewModel;
    layout: GridLayout;
    plotData: DataItem[];
    plotMeta: Map<string, TimeSeriesMeta>;
    targetLen: number;
    intervalSecs: number;
};

/** A simple view: one chart for each metric, in one column or two. */
function SimpleGrid(props: SimpleGridProps): JSX.Element {
    const { yvals, cols1, cols2, columns, sameRange } = props.layout;
    return (
        <div class="flex flex-col flex-grow mb-0 overflow-y-auto">
            <div
                class={clsx("sysinfo-grid", {
                    "grid-cols-1": cols1(),
                    "grid-cols-2": cols2(),
                })}
            >
                <For each={yvals()}>
                    {(yval, i) => (
                        <SingleLinePlot
                            plotData={props.plotData}
                            yval={yval}
                            yvalMeta={props.plotMeta.get(yval)}
                            blockId={props.model.blockId}
                            defaultColor={"var(--accent-color)"}
                            targetLen={props.targetLen}
                            intervalSecs={props.intervalSecs}
                            syncKey={`sysinfo-${props.model.blockId}`}
                            timeAxis={showsTimeAxis(i(), yvals().length, columns())}
                            yLabels={showsYLabels(i(), columns(), sameRange())}
                            top={inTopRow(i(), columns())}
                        />
                    )}
                </For>
            </div>
        </div>
    );
}

type MeasureTableScrollProps = {
    overview: boolean;
    plotData: DataItem[];
    keys: string[];
    focus: AreaChoice;
};

/**
 * The figures as a table instead of the charts. It lists what the view shows: an
 * Advanced view's area, or exactly the measures a simple view charts. It scrolls
 * when it is taller than the pane.
 */
function MeasureTableScroll(props: MeasureTableScrollProps): JSX.Element {
    return (
        <div class="sysinfo-table-scroll">
            <Show when={props.overview} fallback={<MeasureTable plotData={props.plotData} keys={props.keys} />}>
                <MeasureTable plotData={props.plotData} focus={props.focus} />
            </Show>
        </div>
    );
}

function SysinfoViewInner(props: SysinfoViewProps): JSX.Element {
    const { model } = props;

    // Paused: the charts hold what they show while samples keep arriving.
    const [paused, setPaused] = createSignal(false);
    const [plotData, setPlotData] = createChartSamples(model, paused);
    const layout = createGridLayout(model);
    const plotMeta = createMemo(() => model.plotMetaAtom());
    const targetLen = createMemo(() => model.numPoints() + 1);
    const intervalSecs = createMemo(() => model.intervalSecsAtom());

    // The pane's zoom scales Sysinfo's text, not its charts (SysinfoZoomContext).
    const zoom = createMemo(() => paneZoom(props.blockId, model.meta()));
    // The floating buttons' width, so the top row's titles keep clear of them.
    const [actionsWidth, setActionsWidth] = createSignal(0);

    const overview = createMemo(() => model.plotTypeSelectedAtom() === AreaPlotType);
    // The figures as a table instead of the charts, in either mode.
    const [table, setTable] = createSignal(false);
    // One control row for both modes: the simple views or the Advanced ones.
    const views = createMemo(() =>
        overview() ? FOCUS_CHOICES : SIMPLE_VIEWS.map((v) => ({ value: v.type, label: v.short }))
    );
    const view = () => (overview() ? model.focus() : model.plotTypeSelectedAtom());
    const onView = (v: string) => (overview() ? model.setFocus(v as AreaChoice) : void model.setSimpleView(v));

    return (
        <SysinfoZoomContext.Provider value={zoom}>
        <div class="sysinfo-pane" style={{ "--sysinfo-actions-w": `${actionsWidth()}px` }}>
            <SysinfoBar
                views={views()}
                view={view()}
                onView={onView}
                windowSecs={model.windowSecs()}
                intervalSecs={intervalSecs()}
                onWindow={(secs) => model.setWindow(secs)}
                paused={paused()}
                onPause={(p) => {
                    setPaused(p);
                    if (!p) setPlotData(model.dataAtom());
                }}
                controls={model.controlsShown()}
                onControls={(shown) => model.setControlsShown(shown)}
                table={table()}
                onTable={setTable}
                onActionsWidth={setActionsWidth}
            />
            <Show
                when={!table()}
                fallback={
                    <MeasureTableScroll
                        overview={overview()}
                        plotData={plotData()}
                        keys={layout.yvals()}
                        focus={model.focus()}
                    />
                }
            >
                <Show
                    when={!overview()}
                    fallback={
                        <Overview
                            plotData={plotData()}
                            targetLen={targetLen()}
                            intervalSecs={intervalSecs()}
                            focus={model.focus()}
                            syncKey={`sysinfo-${model.blockId}`}
                        />
                    }
                >
                    <SimpleGrid
                        model={model}
                        layout={layout}
                        plotData={plotData()}
                        plotMeta={plotMeta()}
                        targetLen={targetLen()}
                        intervalSecs={intervalSecs()}
                    />
                </Show>
            </Show>
        </div>
        </SysinfoZoomContext.Provider>
    );
}

export { SysinfoView };
