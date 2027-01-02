// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// MuxObjectStore — migrated to SolidJS signals.

import { onMuxEvent } from "@/app/store/mps";
import { fetchService } from "./window-credential";
import { WpsEvent } from "@/app/store/mps-events";
import { noteJsonAnswer } from "@/perf/json-continuations";
import { getWebServerEndpoint, isWebServerEndpointSet } from "@/util/endpoints";
import { retryTransient } from "@/util/transient-network";
import { type SignalAtom, fireAndForget } from "@/util/util";
import { batch, createSignal, getOwner, onCleanup } from "solid-js";
import type { MuxObjUpdate } from "@/types/rpc/MuxObjUpdate";
import { flushPendingMuxUpdates, setMuxUpdateApplier } from "./mos-update-queue";

// ---------------------------------------------------------------------------
// Internal types
// ---------------------------------------------------------------------------

type MuxObjectDataItemType<T extends MuxObj> = {
    value: T;
    loading: boolean;
};

// Each cached MuxObject holds a SolidJS signal instead of a Jotai atom.
type MuxObjectValue<T extends MuxObj> = {
    pendingPromise: Promise<T> | null;
    // The last fetch failed without a definitive answer (network error, no
    // endpoint yet). The value is unknown, not null: the next explicit load
    // re-fetches into this same entry. See #3868.
    fetchFailed: boolean;
    // signal getter & setter pair
    getData: () => MuxObjectDataItemType<T>;
    setData: (v: MuxObjectDataItemType<T>) => void;
    refCount: number;
    holdTime: number;
    // Show the stored value again, after the held meta over it changed.
    redraw: () => void;
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function splitORef(oref: string): [string, string] {
    const parts = oref.split(":");
    if (parts.length != 2) {
        throw new Error("invalid oref");
    }
    return [parts[0], parts[1]];
}

function isBlank(str: string): boolean {
    return str == null || str == "";
}

function isBlankNum(num: number): boolean {
    return num == null || isNaN(num) || num == 0;
}

function isValidMuxObj(val: MuxObj): boolean {
    if (val == null) return false;
    return !(isBlank(val.otype) || isBlank(val.oid) || isBlankNum(val.version));
}

function makeORef(otype: string, oid: string): string {
    if (isBlank(otype) || isBlank(oid)) return null;
    return `${otype}:${oid}`;
}

/** Rejection for a backend call made before the CEF bootstrap has set the
 *  backend address. Nothing is sent; callers may retry once it is set. */
class BackendEndpointNotSetError extends Error {
    constructor(methodName: string) {
        super(`${methodName}: backend endpoint not set yet`);
        this.name = "BackendEndpointNotSetError";
    }
}

// A read, so safe to retry when the request never got a response (#3868).
function GetObject<T>(oref: string): Promise<T> {
    return retryTransient(() => callBackendService("object", "GetObject", [oref], true));
}

/** Calls made on a timer while a panel is open (the instance panel asks every 2 s). A fast answer is not news: it goes
 *  to the debug level, which the host drops by default, so a panel left open does not bury the log (#47484). */
const POLLED_METHODS = new Set(["window.ListClosedWindows", "window.PlaceWindowSlots"]);
/** A polled call slower than this is logged at INFO again: a slow srv is worth seeing. */
const POLLED_SLOW_MS = 250;

/** The console method a finished backend call is logged with. */
function backendCallLogLevel(methodName: string, durationMs: number): "log" | "debug" {
    return POLLED_METHODS.has(methodName) && durationMs < POLLED_SLOW_MS ? "debug" : "log";
}

function debugLogBackendCall(methodName: string, durationMs: number, args: any[]) {
    const durationStr = "| " + durationMs + "ms";
    if (backendCallLogLevel(methodName, durationMs) === "debug") {
        console.debug("[service]", methodName, durationStr);
        return;
    }
    if (methodName == "object.UpdateObject" && args.length > 0) {
        console.log("[service] object.UpdateObject", args[0].otype, args[0].oid, durationStr, args[0]);
        return;
    }
    if (methodName == "object.GetObject" && args.length > 0) {
        console.log("[service] object.GetObject", args[0], durationStr);
        return;
    }
    if (methodName == "file.StatFile" && args.length >= 2) {
        console.log("[service] file.StatFile", args[1], durationStr);
        return;
    }
    console.log("[service]", methodName, durationStr);
}

function mpsSubscribeToObject(oref: string): () => void {
    return onMuxEvent(WpsEvent.MuxObjUpdate, (update) => {
            updateMuxObject(update);
        }, oref);
}

function callBackendService(service: string, method: string, args: any[], noUIContext?: boolean): Promise<any> {
    // Module-init reads (window-identity memos, activity polls) can run before
    // the bootstrap sets the endpoint. Don't send them to "http://null".
    if (!isWebServerEndpointSet()) {
        return Promise.reject(new BackendEndpointNotSetError(`${service}.${method}`));
    }
    const startTs = Date.now();
    let uiContext: UIContext = null;
    if (!noUIContext && globalThis.window != null && window.globalAtoms) {
        // During migration, globalAtoms may expose a signal accessor
        const ga = window.globalAtoms as GlobalAtomsType;
        uiContext = typeof ga?.uiContext === "function" ? (ga.uiContext as any)() : null;
    }
    const muxCall: WebCallType = {
        service,
        method,
        args,
        uicontext: uiContext,
    };
    const methodName = `${service}.${method}`;
    const usp = new URLSearchParams();
    usp.set("service", service);
    usp.set("method", method);

    // Audit C3: the `?authkey=` query-string fallback was removed on
    // every HTTP route. The service route is the window's: it is shown the window credential in the X-AuthKey header.
    const url = getWebServerEndpoint() + "/agentmux/service?" + usp.toString();
    const fetchPromise = fetchService(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(muxCall),
    });
    return fetchPromise
        .then((resp) => {
            if (!resp.ok) {
                throw new Error(`call ${methodName} failed: ${resp.status} ${resp.statusText}`);
            }
            return resp.json();
        })
        .then((respData: WebReturnType) => {
            noteJsonAnswer(`service:${methodName}`);
            if (respData == null) return null;
            if (respData.updates != null) {
                // Updates the event stream delivered before this response are applied first, so the response's own
                // (older or newer by version) are judged against them.
                flushPendingMuxUpdates();
                updateMuxObjects(respData.updates);
            }
            if (respData.error != null) throw new Error(`call ${methodName} error: ${respData.error}`);
            debugLogBackendCall(methodName, Date.now() - startTs, args);
            return respData.data;
        });
}

// ---------------------------------------------------------------------------
// MuxObject cache — signals replace Jotai atoms
// ---------------------------------------------------------------------------

const muxObjectValueCache = new Map<string, MuxObjectValue<any>>();
const defaultHoldTime = 5000;

// ---------------------------------------------------------------------------
// Meta shown ahead of srv
// ---------------------------------------------------------------------------

// A pick in a menu shows at once: its keys lie over the stored object, for every reader, until the save has been
// read back. Each key carries the number of the pick that set it, so an older pick's answer leaves a newer one alone.
const heldMeta = new Map<string, Map<string, { value: unknown; seq: number }>>();
let heldSeq = 0;

function withHeldMeta<T extends MuxObj>(oref: string, data: MuxObjectDataItemType<T>): MuxObjectDataItemType<T> {
    const held = heldMeta.get(oref);
    if (held == null || data.value == null) return data;
    const meta: Record<string, unknown> = { ...(data.value as { meta?: Record<string, unknown> }).meta };
    for (const [key, { value }] of held) {
        if (value == null) delete meta[key];
        else meta[key] = value;
    }
    return { ...data, value: { ...data.value, meta } };
}

/**
 * Show `meta` on an object at once, before srv has it (a `null` value hides that key). The returned call takes it off
 * again, leaving any key a later call holds; it answers whether any key was still this call's.
 */
function holdMeta(oref: string, meta: MetaType): () => boolean {
    const seq = ++heldSeq;
    const held = heldMeta.get(oref) ?? new Map<string, { value: unknown; seq: number }>();
    for (const [key, value] of Object.entries(meta)) held.set(key, { value, seq });
    heldMeta.set(oref, held);
    muxObjectValueCache.get(oref)?.redraw();
    return () => {
        let latest = false;
        for (const key of Object.keys(meta)) {
            if (held.get(key)?.seq !== seq) continue;
            held.delete(key);
            latest = true;
        }
        if (!latest) return false;
        if (held.size === 0) heldMeta.delete(oref);
        muxObjectValueCache.get(oref)?.redraw();
        return true;
    };
}

function createMuxValueObject<T extends MuxObj>(oref: string, shouldFetch: boolean): MuxObjectValue<T> {
    let stored: MuxObjectDataItemType<T> = { value: null, loading: true };
    const [getData, setShown] = createSignal<MuxObjectDataItemType<T>>(stored);
    const redraw = () => void setShown(() => withHeldMeta(oref, stored));
    const wov: MuxObjectValue<T> = {
        pendingPromise: null,
        fetchFailed: false,
        getData,
        setData: (v) => {
            stored = v;
            redraw();
        },
        redraw,
        refCount: 0,
        holdTime: Date.now() + 5000,
    };
    if (!shouldFetch) return wov;
    startFetch(wov, oref);
    return wov;
}

/** Fetch `oref` into `wov` — the same entry, so existing subscribers of its
 *  signal see the result. Returns the fetch promise (rejects on failure). */
function startFetch<T extends MuxObj>(wov: MuxObjectValue<T>, oref: string): Promise<T> {
    const startTs = Date.now();
    const localPromise = GetObject<T>(oref);
    wov.pendingPromise = localPromise;
    wov.fetchFailed = false;
    localPromise.then((val) => {
        if (wov.pendingPromise !== localPromise) return;
        const [otype, oid] = splitORef(oref);
        if (val != null) {
            if ((val as any)["otype"] != otype) throw new Error("GetObject returned wrong type");
            if ((val as any)["oid"] != oid) throw new Error("GetObject returned wrong id");
        }
        wov.pendingPromise = null;
        // An update that arrived while the fetch was on its way may be newer than
        // what the fetch read: the older one must not replace it.
        const cur = wov.getData().value;
        if (val != null && cur != null && cur.version >= val.version) return;
        wov.setData({ value: val, loading: false });
        console.log("MuxObj resolved", oref, Date.now() - startTs + "ms");
    }).catch((err) => {
        if (wov.pendingPromise !== localPromise) return;
        wov.pendingPromise = null;
        // A backend "not found" rejection (get_object_by_oref's
        // `Err(format!("not found: {}", oref_str))`, object_helpers.rs) is a
        // DEFINITIVE answer, not a transient failure — resolve loading so
        // callers checking getMuxObjectLoadingAtom (e.g. swarm-model.ts's
        // hasRenderableBlock) can actually distinguish "confirmed absent"
        // from "still fetching" instead of this oref staying stuck at
        // loading:true forever (reagentx P1 on #2438, second pass).
        if (err instanceof Error && err.message.includes("not found: " + oref)) {
            wov.setData({ value: null, loading: false });
            return;
        }
        // Any OTHER error (network failure after retries, endpoint not set
        // yet) says nothing about the object. Leave loading as-is and mark
        // the entry so loadAndPinMuxObject re-fetches instead of returning
        // this null as if it were the answer — that null is what aborted
        // initMux with "did not load" in #3868.
        wov.fetchFailed = true;
    });
    return localPromise;
}

function getMuxObjectValue<T extends MuxObj>(oref: string, createIfMissing = true): MuxObjectValue<T> {
    let wov = muxObjectValueCache.get(oref);
    if (wov === undefined && createIfMissing) {
        wov = createMuxValueObject(oref, true);
        muxObjectValueCache.set(oref, wov);
    }
    return wov;
}

/** `sameVersion` also takes what is read at the cached version: for an object srv reads differently without having
 *  changed it (a value it can open only now). A newer cached version, or a delete meanwhile, still wins. */
function reloadMuxObject<T extends MuxObj>(oref: string, opts?: { sameVersion?: boolean }): Promise<T> {
    let wov = muxObjectValueCache.get(oref);
    if (wov === undefined) {
        wov = getMuxObjectValue<T>(oref, true);
        return wov.pendingPromise!;
    }
    const before = wov.getData();
    const read = GetObject<T>(oref).then((val) => {
        // As in startFetch: a push that landed while this was on its way may be newer than what was read, or a
        // delete. Then what is cached stays, and the caller gets that too.
        const cur = wov!.getData();
        const deleted = cur !== before && cur.value == null;
        const keep =
            val != null &&
            cur.value != null &&
            (opts?.sameVersion ? cur.value.version > val.version : cur.value.version >= val.version);
        if (deleted || keep) return cur.value as T;
        wov!.setData({ value: val, loading: false });
        return val;
    });
    // A caller that waits gets the rejection; for one that doesn't, there is nobody to tell.
    read.catch(() => {});
    return read;
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/**
 * Returns a SignalAtom for a MuxObject — callable as a getter, writable via ._set().
 * Calling the atom reads the current value (reactive in SolidJS components).
 * Setting via ._set() updates the local cache and optionally pushes to the server.
 */
function getMuxObjectAtom<T extends MuxObj>(oref: string): SignalAtom<T> {
    // Resolve the cache entry on every read rather than capturing it once.
    //
    // `cleanMuxObjectCache` (below) evicts any entry with `refCount === 0` once
    // its holdTime lapses, and this function — unlike `useMuxObjectValue` —
    // deliberately takes no refCount, because it has no lifecycle hook to give
    // one back. So an atom that captured its `wov` kept reading a signal that
    // nothing writes to after the first eviction: `updateMuxObject` re-resolves
    // the oref, gets a NEW entry, and writes there. The object looked updated
    // from the store's side (it even logs "MuxObj updated") while every
    // component holding the stale closure was frozen on the pre-eviction value,
    // permanently and silently.
    //
    // This bit surfaced as "Ctrl+Wheel zoom does nothing in the agent Shell
    // drawer" — its sub-block is headless, so nothing else holds a refCount on
    // it, and it was always evicted within a GC tick or two. A top-level
    // terminal pane's block is held by layout code through `useMuxObjectValue`,
    // which is why the same gesture kept working there. Reopening the drawer
    // "fixed" it only because that rebuilt the atom against the fresh entry.
    //
    // Late-binding keeps the read reactive (getData() still tracks the current
    // signal) and lets an evicted entry transparently re-fetch, at the cost of
    // one Map lookup per read.
    // Pin the entry for the caller's reactive lifetime when there is one.
    //
    // Late-binding the read (below) is not enough on its own: a SolidJS memo or
    // effect only re-runs when a signal IT IS SUBSCRIBED TO changes. Once the
    // entry is evicted and `updateMuxObject` re-creates it, the new entry has a
    // BRAND NEW signal that no existing dependent is subscribed to, so nothing
    // ever re-triggers them — they never re-read, and late-binding never gets a
    // chance to help. Keeping the entry alive for as long as a reactive owner
    // depends on it preserves signal identity, which is what reactivity needs.
    //
    // Guarded on `getOwner()`: outside a reactive root there is no cleanup hook
    // to hand the refCount back, and an unconditional increment would pin every
    // oref forever — turning a staleness bug into an unbounded cache leak.
    const owner = getOwner();
    if (owner != null) {
        const pinned = getMuxObjectValue<T>(oref);
        pinned.refCount++;
        onCleanup(() => {
            pinned.refCount--;
        });
    }
    const atom = () => getMuxObjectValue<T>(oref).getData().value;
    (atom as any)._set = (value: T | ((prev: T) => T)) => {
        const nextValue =
            typeof value === "function"
                ? (value as (prev: T) => T)(getMuxObjectValue<T>(oref).getData().value)
                : value;
        setObjectValue(nextValue, false);
    };
    return atom as unknown as SignalAtom<T>;
}

/** Returns a signal accessor for the loading state. */
function getMuxObjectLoadingAtom(oref: string): () => boolean {
    const wov = getMuxObjectValue(oref);
    return () => {
        const d = wov.getData();
        return d.loading ? null : d.loading;
    };
}

/**
 * SolidJS hook: returns [valueAccessor, loadingAccessor].
 * Must be called inside a component or reactive root.
 * Manages refCount and cleanup automatically.
 */
function useMuxObjectValue<T extends MuxObj>(oref: string): [() => T, () => boolean] {
    const wov = getMuxObjectValue<T>(oref);
    wov.refCount++;
    onCleanup(() => {
        wov.refCount--;
    });
    return [
        () => wov.getData().value,
        () => wov.getData().loading,
    ];
}

function loadAndPinMuxObject<T extends MuxObj>(oref: string): Promise<T> {
    const wov = getMuxObjectValue<T>(oref);
    wov.refCount++;
    if (wov.pendingPromise == null) {
        if (wov.fetchFailed) return startFetch(wov, oref);
        const dataValue = wov.getData();
        return Promise.resolve(dataValue.value);
    }
    return wov.pendingPromise;
}

function updateMuxObject(update: MuxObjUpdate) {
    if (update == null) return;
    const oref = makeORef(update.otype, update.oid);
    if (update.updatetype != "delete" && !isValidMuxObj(update.obj)) {
        console.log("invalid wave object update", update);
        return;
    }
    // An object first heard of through an update (a block the backend just
    // created) needs no fetch: the update carries it. Fetching it anyway cost a
    // backend call per new pane, tab and layout.
    let wov = muxObjectValueCache.get(oref);
    if (wov === undefined) {
        wov = createMuxValueObject(oref, false);
        muxObjectValueCache.set(oref, wov);
    }
    if (update.updatetype == "delete") {
        console.log("MuxObj deleted", oref);
        wov.setData({ value: null, loading: false });
    } else {
        const curValue = wov.getData();
        if (curValue.value != null && curValue.value.version >= update.obj.version) {
            return;
        }
        console.log("MuxObj updated", oref);
        wov.setData({ value: update.obj, loading: false });
    }
    wov.fetchFailed = false;
    wov.holdTime = Date.now() + defaultHoldTime;
}

/**
 * Re-fetch every cached object still in use and keep what is newer than the cache, for after
 * srv dropped events for this window (`ws:eventsdropped`, store/resync.ts): the window is as
 * stale as the last update it got. A fetched object only replaces the cached one when its
 * version is higher, so a push that landed while the fetch was in flight is not overwritten;
 * one srv no longer has (a dropped delete) is cleared. Fetches run a few at a time, since the
 * machine that dropped events is one that is already struggling. Returns how many changed.
 */
async function resyncMuxObjects(concurrency = 4): Promise<number> {
    flushPendingMuxUpdates();
    const now = Date.now();
    const orefs: string[] = [];
    for (const [oref, wov] of muxObjectValueCache) {
        if (wov.getData().value != null && (wov.refCount > 0 || wov.holdTime > now)) orefs.push(oref);
    }
    const fresh = new Map<string, MuxObj | null>();
    let next = 0;
    const worker = async () => {
        while (next < orefs.length) {
            const oref = orefs[next++];
            try {
                fresh.set(oref, await GetObject<MuxObj>(oref));
            } catch (err) {
                if (err instanceof Error && err.message.includes("not found: " + oref)) fresh.set(oref, null);
                // Any other failure says nothing about the object: keep what is cached.
            }
        }
    };
    await Promise.all(Array.from({ length: Math.min(concurrency, orefs.length) }, worker));
    let changed = 0;
    batch(() => {
        for (const [oref, val] of fresh) {
            const wov = muxObjectValueCache.get(oref);
            const cur = wov?.getData().value;
            if (wov == null || cur == null) continue;
            if (val == null || val.version > cur.version) {
                wov.setData({ value: val, loading: false });
                changed++;
            }
        }
    });
    return changed;
}

function updateMuxObjects(vals: MuxObjUpdate[]) {
    // batch() so a single RPC response carrying multiple related updates
    // (e.g. CloseTab's [delete Tab, update Workspace] pair) applies as one
    // atomic reactive flush. Without it, each setData() below propagates
    // synchronously and independently: the deleted tab's own signal went
    // null (blanking its still-mounted <Tab>'s name) a full reactive
    // update BEFORE the workspace update removed it from the tab strip's
    // <For> list, so the tab visibly flashed blank in place before
    // disappearing. See docs/specs/SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md §6.
    batch(() => {
        for (const val of vals) {
            updateMuxObject(val);
        }
    });
}

// Single-object update events are applied a frame later through the queue, in one reactive flush per slice.
setMuxUpdateApplier(updateMuxObjects);

function cleanMuxObjectCache() {
    const now = Date.now();
    for (const [oref, wov] of muxObjectValueCache) {
        if (wov.refCount == 0 && wov.holdTime < now) {
            muxObjectValueCache.delete(oref);
        }
    }
}

// Periodically clean up stale MuxObject cache entries
setInterval(cleanMuxObjectCache, 30000);

/**
 * Diagnostic-only snapshot of `muxObjectValueCache` — added while
 * investigating a 2026-09-20 latency/memory report. `pinnedEntries` is the
 * count with `refCount > 0`: these survive `cleanMuxObjectCache` regardless
 * of `holdTime`, since #3454 made `getMuxObjectAtom` pin an entry for its
 * calling reactive owner's entire lifetime (see that function's own doc
 * comment). A `pinnedEntries` count that climbs without bound and never
 * comes back down as panes go dormant/close would point at exactly that
 * mechanism; see `frontend/app/diag/atom-cache-diagnostic.ts`, which reports
 * this alongside `block-atom-cache.ts`'s and the block registry's own stats.
 */
function getMuxObjectCacheStats(): { totalEntries: number; pinnedEntries: number; totalRefCount: number } {
    let pinnedEntries = 0;
    let totalRefCount = 0;
    for (const wov of muxObjectValueCache.values()) {
        if (wov.refCount > 0) pinnedEntries++;
        totalRefCount += wov.refCount;
    }
    return { totalEntries: muxObjectValueCache.size, pinnedEntries, totalRefCount };
}

/** Non-reactive read of an object already in the cache: undefined when it is not (it never starts a fetch). */
function peekMuxObject<T extends MuxObj>(oref: string): T | undefined {
    return getMuxObjectValue<T>(oref, false)?.getData().value;
}

/** Non-reactive read — returns the current value without tracking. */
function getObjectValue<T extends MuxObj>(oref: string): T {
    const wov = getMuxObjectValue<T>(oref);
    return wov.getData().value;
}

function setObjectValue<T extends MuxObj>(value: T, pushToServer?: boolean) {
    const oref = makeORef(value.otype, value.oid);
    const wov = getMuxObjectValue(oref, false);
    if (wov === undefined) return;
    wov.setData({ value, loading: false });
    if (pushToServer) {
        // The same call as ObjectService.UpdateObject (services.ts); services.ts imports this module, so it can't be imported here.
        fireAndForget(() => callBackendService("object", "UpdateObject", [value, false]));
    }
}

export {
    backendCallLogLevel,
    callBackendService,
    getObjectValue,
    getMuxObjectAtom,
    getMuxObjectCacheStats,
    getMuxObjectLoadingAtom,
    holdMeta,
    loadAndPinMuxObject,
    makeORef,
    peekMuxObject,
    reloadMuxObject,
    resyncMuxObjects,
    updateMuxObject,
    updateMuxObjects,
    useMuxObjectValue,
    mpsSubscribeToObject,
};
