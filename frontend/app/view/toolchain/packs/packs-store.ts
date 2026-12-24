// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The installed packs and the questions waiting for the person, kept current from the `packs:changed` event.

import { createSignal } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { packsApi, type PackAsk, type PackList, type PackRow } from "./packs-api";

const [packs, setPacks] = createSignal<PackRow[]>([]);
const [waiting, setWaiting] = createSignal<PackAsk[]>([]);
const [loadError, setLoadError] = createSignal<string | null>(null);
const [loaded, setLoaded] = createSignal(false);
const [notice, setNotice] = createSignal<string | null>(null);
let following = false;

export { loaded as packsLoaded, loadError as packsLoadError, notice as packsNotice, packs, waiting as packsWaiting };

export function setPackList(list: PackList): void {
    setPacks(list.packs ?? []);
    setWaiting(list.waiting ?? []);
    setNotice(list.notice ?? null);
    setLoadError(null);
    setLoaded(true);
}

/** Fetch the list now. A failure keeps the last one and says why. */
export async function refreshPacks(): Promise<void> {
    try {
        setPackList(await packsApi.list());
    } catch (e) {
        setLoadError(e instanceof Error ? e.message : String(e));
        setLoaded(true);
    }
}

/** A question just staged: shown at once, in place of any earlier one for the same pack. */
export function addPackAsk(ask: PackAsk): void {
    setWaiting((cur) => [...cur.filter((a) => a.id !== ask.id), ask]);
}

export function startPacks(): void {
    if (!following) {
        following = true;
        // Not in the generated event types until srv defines it.
        onMuxEvent("packs:changed" as Parameters<typeof onMuxEvent>[0], () => void refreshPacks());
    }
    void refreshPacks();
}

/** For tests: forget what was loaded. */
export function resetPacksForTests(): void {
    following = false;
    setPacks([]);
    setWaiting([]);
    setLoadError(null);
    setLoaded(false);
    setNotice(null);
}
