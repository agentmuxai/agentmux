// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Who is watching this computer's agents now, for the status bar's "<n> viewing" chip and its panel
// (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.2): srv's
// `viewer.watching`, reloaded when a feed opens or closes (`viewerwatching:changed`) and when a device is paired,
// revoked or stopped (`viewerdevices:changed`), grouped by device, and Stop viewing, which ends what a device watches
// now without removing its pairing.

import { createSignal, onCleanup } from "solid-js";

import { createDomainStore } from "@/app/store/domain-store";
import { RpcApi, type ViewerWatchingResult } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** A device "drives" an agent while it has sent it a message in the last two minutes (§5.2). */
export const DRIVING_MS = 120_000;

/** One device watching, with each agent it watches. */
export interface Viewer {
    device_id: string;
    device_name: string;
    device_kind: string;
    /** When its first open feed here opened (unix ms). */
    since_ms: number;
    /** `block_id`: the agent's pane here, when srv still has the agent registered. */
    agents: { agent: string; block_id?: string; since_ms: number; driving: boolean }[];
    driving: boolean;
}

/** srv's answer with the local time it arrived, to tell srv's clock now. */
type Loaded = ViewerWatchingResult & { local_ms: number };

/** The devices watching in `result`, each once, the longest watching first; `srvNowMs` is srv's clock now. */
export function viewersOf(result: ViewerWatchingResult | null, srvNowMs: number): Viewer[] {
    const byDevice = new Map<string, Viewer>();
    for (const w of result?.watching ?? []) {
        const driving = w.last_sent_ms != null && srvNowMs - w.last_sent_ms < DRIVING_MS;
        let viewer = byDevice.get(w.device_id);
        if (!viewer) {
            viewer = {
                device_id: w.device_id,
                device_name: w.device_name,
                device_kind: w.device_kind,
                since_ms: w.since_ms,
                agents: [],
                driving: false,
            };
            byDevice.set(w.device_id, viewer);
        }
        const known = viewer.agents.find((a) => a.agent === w.agent);
        if (known) {
            // Two feeds of one agent (two panes on the viewing computer): one entry.
            known.since_ms = Math.min(known.since_ms, w.since_ms);
            known.driving ||= driving;
        } else {
            viewer.agents.push({ agent: w.agent, block_id: w.block_id, since_ms: w.since_ms, driving });
        }
        viewer.since_ms = Math.min(viewer.since_ms, w.since_ms);
        viewer.driving ||= driving;
    }
    const viewers = [...byDevice.values()];
    for (const v of viewers) v.agents.sort((a, b) => a.since_ms - b.since_ms || a.agent.localeCompare(b.agent));
    return viewers.sort((a, b) => a.since_ms - b.since_ms || a.device_name.localeCompare(b.device_name));
}

/** Who watches the agent of the pane `blockId`, each device once, and whether it drives that agent. */
export function viewersOfPane(viewers: Viewer[], blockId: string): { device_id: string; device_name: string; device_kind: string; driving: boolean }[] {
    return viewers.flatMap((v) => {
        const here = v.agents.find((a) => a.block_id === blockId);
        return here ? [{ device_id: v.device_id, device_name: v.device_name, device_kind: v.device_kind, driving: here.driving }] : [];
    });
}

const store = createDomainStore<Loaded | null>({
    initial: null,
    events: ["ViewerWatchingChanged", "ViewerDevicesChanged"],
    load: async () => ({ ...(await RpcApi.ViewerWatchingCommand(TabRpcClient)), local_ms: Date.now() }),
});

/** How often "driving" is looked at again while anyone watches: it ends two minutes after the last send. */
const TICK_MS = 15_000;

export type ViewingState = ReturnType<typeof createViewing>;

export function createViewing() {
    store.follow();
    const [now, setNow] = createSignal(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), TICK_MS);
    onCleanup(() => window.clearInterval(timer));

    const viewers = () => {
        const loaded = store.data();
        if (!loaded) return [];
        return viewersOf(loaded, loaded.now_ms + (now() - loaded.local_ms));
    };
    const [stopping, setStopping] = createSignal<string | null>(null);
    const [error, setError] = createSignal<string | null>(null);

    const stop = async (viewer: Viewer) => {
        setStopping(viewer.device_id);
        try {
            await RpcApi.ViewerStopWatchingCommand(TabRpcClient, { device_id: viewer.device_id, resume: false });
            setError(null);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setStopping(null);
        }
    };

    return { viewers, loaded: () => store.data() !== null, stopping, error, stop };
}
