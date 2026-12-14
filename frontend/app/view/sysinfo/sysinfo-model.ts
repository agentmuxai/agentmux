// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { atoms } from "@/store/global";
import { MENU_ICON } from "@/app/util/menu-icons";
import type { SignalAtom } from "@/util/util";
import * as util from "@/util/util";
import { createSignalAtom } from "@/util/util";
import { createMemo } from "solid-js";

import { WpsEvent } from "@/app/store/mps-events";
import { getConnStatusAtom } from "@/store/global";

import { readMuxEventHistory } from "@/app/store/mps-history";
import type { ConnStatus } from "@/types/rpc/ConnStatus";
import { GapBackfiller } from "./sysinfo-backfill";
import { type AreaChoice, FOCUS_CHOICES, MAX_WINDOW_POINTS, toAreaChoice } from "./sysinfo-overview-data";
import { AreaPlotType, DataItem, DefaultNumPoints, DefaultPlotMeta, DefaultPlotType, PlotTypes, SIMPLE_VIEWS } from "./sysinfo-types";
import { coversGap, gapBetween, isStepRow } from "./sysinfo-gap";
import { convertTimeSeriesToDataItem, getGapThresholdMs } from "./sysinfo-util";

// ---------------------------------------------------------------------------
// Sample ring-buffer reducer
// ---------------------------------------------------------------------------

/** Least time between two gap backfills, so a machine that stalls often isn't asked for history in a loop. */
const BACKFILL_MIN_INTERVAL_MS = 5000;

/** The newest sample that is a reading, not a gap marker. */
function lastRealSample(state: DataItem[]): DataItem | null {
    for (let i = state.length - 1; i >= 0; i--) {
        if (state[i].blank !== 1) return state[i];
    }
    return null;
}

function makeBlankItem(template: DataItem, ts: number): DataItem {
    const blank: DataItem = { ts };
    for (const key in template) {
        if (key !== "ts") (blank as any)[key] = NaN;
    }
    (blank as any).blank = 1;
    return blank;
}

type SampleAction =
    | { type: "RESET"; items: DataItem[]; intervalSecs: number; numPoints: number }
    | { type: "MERGE"; items: DataItem[]; intervalSecs: number; numPoints: number }
    | { type: "APPEND"; item: DataItem; intervalSecs: number; numPoints: number };

/**
 * How far ahead of the newest sample a point must sit before the jump counts
 * as a real BACKWARDS clock step rather than ordinary slew.
 *
 * This governs only whether a visible break is drawn. It is NOT a retention
 * tolerance: which points may remain is decided separately and strictly
 * (`d.ts <= newest`), because any retained point ahead of the newest sample
 * leaves the series non-monotonic regardless of how it got there. Sharing one
 * threshold for both jobs was reagentx's P1 on PR #2832.
 *
 * Sample timestamps are wall-clock (`SystemTime::now()` in
 * `crates/srv-core/src/backend/sysinfo.rs`), so they can jump backwards on an NTP
 * correction, a manual clock set, or a VM resume. Both of this reducer's
 * original trim/gap rules assumed time only moves forward, which made a
 * backwards step permanently corrupt the series — see this module's tests and
 * `frontend/app/statusbar/backend-uptime.ts` for the live 2081 -> 2026 case.
 *
 * Reuses the same threshold as a "true break" so slew (a sub-tick nudge) keeps
 * the history while a real step clears it.
 */
function staleAheadCutoff(newestTs: number, intervalSecs: number): number {
    return newestTs + getGapThresholdMs(intervalSecs);
}

/**
 * Keep only a strictly increasing run, anchored on the NEWEST sample: walk
 * backwards from the end and drop any earlier entry that isn't strictly older
 * than the one after it.
 *
 * Needed because persisted history arrives in ring (insertion) order, not
 * timestamp order — so a clock step leaves earlier slots holding LATER
 * timestamps. Bracketing such a seam with `prev.ts + 1` / `cur.ts - 1` blanks
 * cannot repair that (the blanks inherit the same inversion), which was
 * codex's P2 on PR #2832: history `[10000, 8000]` emitted
 * `10000, 10001, 7999, 8000`. Dropping the superseded segment is the only
 * monotonic answer, and anchoring on the newest sample is what makes it the
 * *right* segment to drop — the post-step samples are the live ones.
 */
function keepStrictlyIncreasing(items: DataItem[]): DataItem[] {
    const kept: DataItem[] = [];
    let limit = Infinity;
    for (let i = items.length - 1; i >= 0; i--) {
        if (items[i].ts < limit) {
            kept.push(items[i]);
            limit = items[i].ts;
        }
    }
    return kept.reverse();
}

export function sampleReducer(state: DataItem[], action: SampleAction): DataItem[] {
    if (action.type === "RESET") {
        const { items, intervalSecs, numPoints } = action;
        if (items.length === 0) return [];
        const targetLen = numPoints + 1;
        const gapThreshold = getGapThresholdMs(intervalSecs);
        // Ring order is insertion order, so the LAST item is the newest by
        // arrival even when the clock stepped mid-history; anchor both bounds
        // on it and drop anything stamped implausibly far ahead of it.
        const latestTs = items[items.length - 1].ts;
        const cutoffTs = latestTs - intervalSecs * 1000 * targetLen;
        // Window-trim first, then enforce monotonicity — `keepStrictlyIncreasing`
        // subsumes "drop anything ahead of the newest sample" (reagentx P1)
        // and also repairs out-of-order ring content in general (codex P2).
        const filtered = keepStrictlyIncreasing(items.filter((d) => d.ts >= cutoffTs));
        if (filtered.length === 0) return [];
        const template = filtered[filtered.length - 1];
        const result: DataItem[] = [];
        if (filtered[0].ts > cutoffTs) {
            result.push(makeBlankItem(template, cutoffTs));
            result.push(makeBlankItem(template, filtered[0].ts - 1));
        }
        result.push(filtered[0]);
        for (let i = 1; i < filtered.length; i++) {
            const prev = filtered[i - 1];
            const cur = filtered[i];
            // A backwards seam can't reach here: `keepStrictlyIncreasing`
            // above guarantees `cur.ts > prev.ts`, so this only ever sees a
            // genuine forward gap.
            if (cur.ts - prev.ts > gapThreshold) {
                result.push(...gapBetween(prev, cur, (ts) => makeBlankItem(template, ts)));
            }
            result.push(cur);
        }
        return result;
    }

    if (action.type === "MERGE") {
        // Samples fetched from history for a gap, added to what the series already
        // has: the union by timestamp (a sample already here wins), in time order,
        // then laid out as RESET lays out history, so each gap still left gets its
        // break markers and a filled one loses them. Nothing is cleared, so the
        // chart never goes blank for it.
        //
        // Only history older than the newest sample held is taken. History only
        // ever fills a gap behind the live samples; one stamped later than them is
        // from before a backwards clock step (the ring still holds those), and as
        // the newest it would make RESET's window drop the live samples.
        const byTs = new Map<number, DataItem>();
        let known = 0;
        let newest = -Infinity;
        for (const d of state) {
            if (d.blank === 1 || isStepRow(d)) continue;
            byTs.set(d.ts, d);
            known++;
            newest = Math.max(newest, d.ts);
        }
        for (const d of action.items) {
            if (d.ts < newest && !byTs.has(d.ts)) byTs.set(d.ts, d);
        }
        if (byTs.size === known) return state;
        const merged = [...byTs.values()].sort((a, b) => a.ts - b.ts);
        return sampleReducer([], { ...action, type: "RESET", items: merged });
    }

    if (action.type === "APPEND") {
        const { item, intervalSecs, numPoints } = action;
        const intervalMs = intervalSecs * 1000;

        // TWO SEPARATE QUESTIONS, deliberately not sharing a threshold
        // (reagentx P1 on PR #2832 — the first version of this fix used one
        // for both and reintroduced the very defect it set out to remove):
        //
        //   1. WHICH POINTS MAY REMAIN — anything stamped ahead of this sample
        //      must go, with no tolerance. The window trim below can never
        //      remove them (their ts exceeds any cutoff derived from the new,
        //      earlier ts, so `d.ts >= cutoffTs` stays true forever), and
        //      keeping even one leaves the series non-monotonic. Using the
        //      step threshold here let a point in `(item.ts, item.ts +
        //      threshold]` survive and sit AFTER the new sample in x.
        //      Strict `<`, not `<=`: a buffered point sharing this sample's
        //      exact ts is superseded by it, and keeping both would put two
        //      points on the same x.
        const fresh = state.filter((d) => d.ts < item.ts);
        //
        //   2. WAS THIS A STEP, OR JUST SLEW — only a jump past the gap
        //      threshold is a real discontinuity worth drawing a break for. A
        //      sub-tick nudge silently drops the one overtaken point (rule 1
        //      still applies) rather than scarring the chart with a sentinel.
        const clockStepped = state.some((d) => d.ts > staleAheadCutoff(item.ts, intervalSecs));

        const cutoffTs = item.ts - intervalMs * (numPoints + 1);
        const trimmed = fresh.filter((d) => d.ts >= cutoffTs);
        const last = trimmed.length > 0 ? trimmed[trimmed.length - 1] : null;

        if (clockStepped) {
            // A real discontinuity: mark it so the line doesn't connect across
            // the seam. Both gap branches below test `gap > ...`, which a
            // negative gap can never satisfy — that's why this is handled here
            // rather than as another case inside them.
            //
            // The sentinel is only inserted when it fits strictly between the
            // two: `last.ts + 1` equals `item.ts` when the surviving point is
            // adjacent to it, and emitting both would put two samples on the
            // same x. The seam is invisible at 1ms anyway.
            if (last && last.ts + 1 < item.ts) {
                return [...trimmed, makeBlankItem(last, last.ts + 1), item];
            }
            return [...trimmed, item];
        }

        if (last && item.ts - last.ts > getGapThresholdMs(intervalSecs)) {
            // No samples for longer than a few ticks: end the line at the last real
            // sample and start it again at this one, as RESET does for history. Both
            // edges get a marker, so the line and the area break at both ends (a
            // marker on the left alone left the area to ramp up from 0 to this
            // sample). A shorter gap is joined by the line between two real
            // readings; no value is repeated to fill it in. A sample whose own window
            // spans the gap (a late tick) is a step across it instead (sysinfo-gap.ts).
            return [...trimmed, ...gapBetween(last, item, (ts) => makeBlankItem(last, ts)), item];
        }

        return [...trimmed, item];
    }

    return state;
}

// ---------------------------------------------------------------------------

/** The plot type a pane's meta selects. */
export function plotTypeOf(meta: MetaType | undefined): string {
    const plotType = meta?.["sysinfo:type"];
    if (typeof plotType === "string" && plotType) return plotType;
    // A pane that saved an area but no plot type did so when the area view was
    // the default: it stays on it.
    return meta?.["sysinfo:focus"] != null ? AreaPlotType : DefaultPlotType;
}

/** What a pane is called: its simple view's label ("All cores"), or the area it shows ("Memory", "Everything"). */
export function viewNameOf(plotType: string, area: AreaChoice): string {
    if (plotType !== AreaPlotType) return SIMPLE_VIEWS.find((v) => v.type === plotType)?.label ?? plotType;
    return FOCUS_CHOICES.find((c) => c.value === area)?.label ?? plotType;
}

/** Sysinfo's state behind its native pane tab (`sysinfoPaneTab`, sysinfo.tsx). */
class SysinfoViewModel {
    viewType: string;
    /** The block's meta — the host context's, reactive. */
    meta: () => MetaType | undefined;
    private ctx: PaneTabHostContext;
    blockId: string;
    viewIcon: () => string;
    viewText: () => string;
    viewName: () => string;
    dataAtom: SignalAtom<Array<DataItem>>;
    loadingAtom: SignalAtom<boolean>;
    numPoints: () => number;
    /** The window chosen in this pane this session, in seconds, until its meta catches up. */
    private windowChoice: SignalAtom<number | null>;
    /** The window shown now, in seconds. */
    windowSecs: () => number;
    /** Counts history loads, so one overtaken by a newer load is dropped. */
    private loadGeneration = 0;
    /** When the last live sample arrived (`performance.now()`), taken or not; `null` before the first. For the stall line (sysinfo-stall.ts). */
    lastSampleAt: number | null = null;
    /** The area the pane shows (`sysinfo:focus`): one alone, or every area (`everything`). */
    focus: () => AreaChoice;
    /** Whether the pane is on screen: a hidden one takes no samples and draws nothing. */
    visible: () => boolean;
    /** Whether the view and time-window buttons are shown (`sysinfo:showcontrols`); hidden until chosen. */
    controlsShown: () => boolean;
    /** The choice made in this pane this session, until its meta catches up; `undefined` before any. */
    private controlsChoice: SignalAtom<boolean | undefined>;
    /** The area chosen in this pane this session, until its meta catches up; `undefined` before any. */
    private focusChoice: SignalAtom<AreaChoice | undefined>;
    metrics: () => string[];
    connection: () => string;
    manageConnection: () => boolean;
    connStatus: () => ConnStatus;
    plotMetaAtom: SignalAtom<Map<string, TimeSeriesMeta>>;
    plotTypeSelectedAtom: () => string;
    intervalSecsAtom: () => number;

    private dispatch(action: SampleAction) {
        this.dataAtom._set(sampleReducer(this.dataAtom(), action));
    }

    resetData(items: DataItem[]) {
        try {
            this.dispatch({
                type: "RESET",
                items,
                intervalSecs: this.getConfiguredInterval(),
                numPoints: this.numPoints(),
            });
        } catch (e) {
            console.error("sysinfo: resetData error", e);
        }
    }

    appendData(item: DataItem) {
        try {
            const previous = lastRealSample(this.dataAtom());
            this.dispatch({
                type: "APPEND",
                item,
                intervalSecs: this.getConfiguredInterval(),
                numPoints: this.numPoints(),
            });
            // The live lane delivers only the newest sample after a stall; the rest
            // are in srv's history. A forward gap past the threshold is fetched, unless the
            // sample covers it (srv's sampler ran late: there is nothing in history to fetch).
            if (
                previous != null &&
                item.ts - previous.ts > getGapThresholdMs(this.getConfiguredInterval()) &&
                !coversGap(previous, item)
            ) {
                this.backfiller.noteGap(previous.ts);
            }
        } catch (e) {
            console.error("sysinfo: appendData error", e);
        }
    }

    /** Merge the history newer than `fromTs` into the series, without clearing it. */
    private async backfillFrom(fromTs: number): Promise<void> {
        const scope = this.connection();
        const history = await readMuxEventHistory(WpsEvent.SysInfo, scope, this.numPoints());
        // The pane switched machines while this was fetching: its series was
        // reloaded for the new one, and these samples belong to the old.
        if (this.connection() !== scope) return;
        const items = history.map(convertTimeSeriesToDataItem).filter((d): d is DataItem => d != null && d.ts > fromTs);
        if (items.length === 0) return;
        this.dispatch({
            type: "MERGE",
            items,
            intervalSecs: this.getConfiguredInterval(),
            numPoints: this.numPoints(),
        });
    }

    private backfiller = new GapBackfiller((fromTs) => this.backfillFrom(fromTs), BACKFILL_MIN_INTERVAL_MS);

    /** Drop any gap still waiting to be fetched; the pane is gone. A pane mounted again with this model backfills as before. */
    dispose() {
        this.backfiller.reset();
    }

    // A native pane tab (Pane Tab contract Phase 2c): built by `create(ctx)`
    // (sysinfo.tsx), it reads and writes its block only through the host
    // context. `viewType` is the manifest's view — "sysinfo", or its legacy
    // twin "cpuplot".
    constructor(ctx: PaneTabHostContext, viewType: string) {
        this.ctx = ctx;
        this.viewType = viewType;
        this.blockId = ctx.blockId;
        this.meta = ctx.meta;

        this.dataAtom = createSignalAtom<DataItem[]>([]);
        this.windowChoice = createSignalAtom<number | null>(null);
        this.focusChoice = createSignalAtom<AreaChoice | undefined>(undefined);
        this.controlsChoice = createSignalAtom<boolean | undefined>(undefined);
        this.controlsShown = createMemo(() => this.controlsChoice() ?? this.meta()?.["sysinfo:showcontrols"] === true);
        this.loadingAtom = createSignalAtom(true);
        this.plotMetaAtom = createSignalAtom(new Map(Object.entries(DefaultPlotMeta)));
        this.manageConnection = createMemo(() => true);

        // Read by the window below.
        this.intervalSecsAtom = createMemo(() => {
            const fullConfig = atoms.fullConfigAtom();
            const val = fullConfig?.settings?.["telemetry:interval"];
            if (val == null || val <= 0) return 1.0;
            return val as number;
        });

        // The window: the time chosen in this pane (its window control, saved in
        // its meta as seconds, so it spans the same time at any sample interval),
        // else a sample count saved before there was a window control, else the
        // global setting, else the default. A choice takes effect at once,
        // before the meta write comes back.
        this.numPoints = createMemo(() => {
            const clamp = (n: number) => Math.max(30, Math.min(MAX_WINDOW_POINTS, n));
            const secs = this.windowChoice() ?? this.meta()?.["graph:windowsecs"];
            if (secs != null && secs > 0) return clamp(Math.round(secs / this.intervalSecsAtom()));
            const chosen = this.meta()?.["graph:numpoints"];
            if (chosen != null && chosen > 0) return clamp(chosen);
            const settingsNumPoints = atoms.fullConfigAtom()?.settings?.["telemetry:numpoints"];
            if (settingsNumPoints != null && settingsNumPoints > 0) return clamp(settingsNumPoints);
            return DefaultNumPoints;
        });

        this.plotTypeSelectedAtom = createMemo(() => plotTypeOf(this.meta()));

        this.metrics = createMemo(() => {
            const plotType = this.plotTypeSelectedAtom();
            const plotData = this.dataAtom();
            try {
                const metrics = PlotTypes[plotType](plotData[plotData.length - 1]);
                if (metrics == null || !Array.isArray(metrics)) return ["cpu"];
                return metrics;
            } catch (e) {
                return ["cpu"];
            }
        });

        this.viewIcon = createMemo(() => "chart-line");

        this.focus = createMemo(() => {
            const chosen = this.focusChoice();
            return chosen !== undefined ? chosen : toAreaChoice(this.meta()?.["sysinfo:focus"]);
        });

        this.visible = createMemo(() => ctx.visibility() === "active");

        this.viewName = createMemo(() => viewNameOf(this.plotTypeSelectedAtom(), this.focus()));

        this.viewText = createMemo(() => "");

        this.windowSecs = createMemo(() => Math.round(this.numPoints() * this.intervalSecsAtom()));

        this.connection = createMemo(() => {
            const blockData = { meta: this.meta() };
            const connValue = blockData?.meta?.connection;
            if (util.isBlank(connValue)) return "local";
            return connValue;
        });

        this.connStatus = createMemo(() => {
            const blockData = { meta: this.meta() };
            const connName = blockData?.meta?.connection;
            const connAtom = getConnStatusAtom(connName);
            return connAtom();
        });

        this.loadInitialData();
    }

    /** Show the last `secs` seconds in this pane: saved in its meta, and its history read again to fill the new window. */
    setWindow(secs: number) {
        this.windowChoice._set(secs);
        void this.ctx.setMeta({ "graph:windowsecs": secs });
        void this.loadInitialData();
    }

    /** Show or hide the view and time-window buttons: saved in the pane's meta. */
    setControlsShown(shown: boolean) {
        this.controlsChoice._set(shown);
        void this.ctx.setMeta({ "sysinfo:showcontrols": shown });
    }

    /** Show one area alone, or every area (`everything`): saved in the pane's meta. */
    setFocus(area: AreaChoice) {
        this.focusChoice._set(area);
        void this.ctx.setMeta({ "sysinfo:focus": area });
    }

    getConfiguredInterval(): number {
        return this.intervalSecsAtom();
    }

    async loadInitialData() {
        // A gap noted for the previous connection means nothing for this one.
        this.backfiller.reset();
        this.loadingAtom._set(true);
        const generation = ++this.loadGeneration;
        try {
            const numPoints = this.numPoints();
            const connName = this.connection();
            const initialData = await readMuxEventHistory(WpsEvent.SysInfo, connName, numPoints);
            // A newer load (another window, another machine) owns the series now;
            // this one's shorter or older history would replace it.
            if (generation !== this.loadGeneration) return;
            const initialDataItems: DataItem[] = initialData.map(convertTimeSeriesToDataItem);
            this.resetData(initialDataItems);
        } catch (e) {
            console.log("Error loading initial data for sysinfo", e);
        } finally {
            if (generation === this.loadGeneration) this.loadingAtom._set(false);
        }
    }

    /**
     * The menus offer what the area buttons do (CPU, Memory, Disk, Network,
     * Everything) in an "Advanced" submenu, under a "Simple" one of the simple
     * views.
     */
    private areaMenuItems(): ContextMenuItem[] {
        const plotType = this.plotTypeSelectedAtom();
        const onAreas = plotType === AreaPlotType;
        const areas = FOCUS_CHOICES.map(
            (c): ContextMenuItem => ({
                label: c.label,
                type: "radio",
                checked: onAreas && this.focus() === c.value,
                click: async () => {
                    this.focusChoice._set(c.value);
                    await this.ctx.setMeta({ "sysinfo:type": AreaPlotType, "sysinfo:focus": c.value });
                },
            })
        );
        const simple = SIMPLE_VIEWS.map(
            (v): ContextMenuItem => ({
                label: v.label,
                type: "radio",
                checked: plotType === v.type,
                click: () => this.setSimpleView(v.type),
            })
        );
        return [
            { label: t("sysinfoMenu.simple"), submenu: simple },
            { label: t("settings.sections.advanced"), submenu: areas },
        ];
    }

    /** Show the simple view saved as `type` (`SIMPLE_VIEWS`). */
    async setSimpleView(type: string) {
        const latest = this.dataAtom()[this.dataAtom().length - 1];
        const metrics = latest ? PlotTypes[type](latest) : [];
        await this.ctx.setMeta({ "sysinfo:type": type, "graph:metrics": metrics });
    }

    getSettingsMenuItems(): ContextMenuItem[] {
        return [{ label: t("sysinfoMenu.plotType"), icon: MENU_ICON.plotType, submenu: this.areaMenuItems() }, { type: "separator" }];
    }

    getBodyContextMenuItems(): ContextMenuItem[] {
        return this.areaMenuItems();
    }

    getDefaultData(): DataItem[] {
        const numPoints = this.numPoints();
        const intervalSecs = this.getConfiguredInterval();
        const currentTime = Date.now() - intervalSecs * 1000;
        const points: DataItem[] = [];
        for (let i = numPoints; i > -1; i--) {
            points.push({ ts: currentTime - i * intervalSecs * 1000 });
        }
        return points;
    }
}

export { SysinfoViewModel };
