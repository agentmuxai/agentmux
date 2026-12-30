// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { isBlank } from "@/util/util";
import { Emitter } from "@/util/emitter";
import { sendRawRpcMessage } from "./ws";
import { announceMpsReconnect } from "./mps-resent";
import { noteListenerTime } from "./ws-slow-handler";
import { noteSwitchActivity } from "./switch-activity";
import { flushPendingMuxUpdates, MUX_OBJ_UPDATE_EVENT, ORDER_INDEPENDENT_EVENTS } from "./mos-update-queue";
import { tabSwitchCoverFading, whenTabSwitchCoverNotFading } from "./tab-switch-cover";
import type { SubscriptionRequest } from "@/app/store/rpc-api";
import type { MuxEvent } from "@/types/rpc/MuxEvent";
import { isNoPayloadMuxEvent, type MuxEventPayloads } from "./mps-events.generated";
import type { WSFileEventData } from "@/types/rpc/WSFileEventData";

type MuxEventSubject = {
    handler: (event: MuxEvent) => void;
    scope?: string;
    /** The caller's own function when `handler` wraps it (onMuxEvent): what a slow-listener line quotes. */
    source?: unknown;
};

type MuxEventSubjectContainer = MuxEventSubject & {
    id: string;
};

type MuxEventSubscription = MuxEventSubject & {
    eventType: string;
};

type MuxEventUnsubscribe = {
    id: string;
    eventType: string;
};

// key is "eventType" or "eventType|oref"
const fileSubjects = new Map<string, SubjectWithRef<WSFileEventData>>();
const muxEventSubjects = new Map<string, MuxEventSubjectContainer[]>();

function mpsReconnectHandler() {
    // What came before the drop and is still held (a tab switch's fade) is handed on first: a subscriber counts what
    // it has had, to tell it from what srv now sends again (mps-resent.ts).
    while (heldEvents.length > 0) {
        // One subscriber's failure must not leave the window without its events: the subscriptions are sent below.
        try {
            dispatchEventNow(heldEvents.shift()!);
        } catch (err) {
            console.error("[mps] a subscriber failed on a held event", err);
        }
    }
    announceMpsReconnect();
    for (const eventType of muxEventSubjects.keys()) {
        updateMuxEventSub(eventType);
    }
}

/**
 * Subscriber count for a single event type past which we warn once. A pane
 * normally holds one subscription per event type, so hundreds of subscribers
 * for one type means a caller is subscribing without unsubscribing.
 *
 * This exists because that leak is otherwise invisible until it takes the app
 * down: issue #3482 accumulated ~43,000 subscribers for `editor:file_changed`,
 * all with the identical scope, and the only symptom until the crash was a
 * resubscribe payload quietly growing by 45 bytes every event.
 */
const SUBSCRIBER_LEAK_WARN_THRESHOLD = 200;
const leakWarnedEventTypes = new Set<string>();

/**
 * Build the resubscribe command for `eventType`.
 *
 * **Scopes are deduplicated.** `scopes` is a subscription filter, so repeating
 * the same scope tells the backend nothing it did not already know — but the
 * array is rebuilt from every live subscriber and re-sent on every subscribe,
 * so a caller that subscribes repeatedly to one scope makes each message
 * bigger than the last. In #3482 that grew to a 2.9 MB message re-sent ~13
 * times a second, which was enough to take the renderer down.
 *
 * Dedup bounds the payload by the number of DISTINCT scopes, which is what it
 * should always have been, and holds even when a caller over-subscribes.
 */
function makeMuxReSubCommand(eventType: string): RpcMessage {
    let subjects = muxEventSubjects.get(eventType);
    if (subjects == null) {
        return { command: "eventunsub", data: eventType };
    }
    let subreq: SubscriptionRequest = { event: eventType, scopes: [], allscopes: false };
    const seen = new Set<string>();
    for (const scont of subjects) {
        if (isBlank(scont.scope)) {
            subreq.allscopes = true;
            subreq.scopes = [];
            break;
        }
        const scope = scont.scope as string;
        if (seen.has(scope)) {
            continue;
        }
        seen.add(scope);
        subreq.scopes.push(scope);
    }
    return { command: "eventsub", data: subreq };
}

function updateMuxEventSub(eventType: string) {
    const command = makeMuxReSubCommand(eventType);
    // console.log("updateMuxEventSub", eventType, command);
    sendRawRpcMessage(command);
}

function muxEventSubscribe(...subscriptions: MuxEventSubscription[]): () => void {
    const unsubs: MuxEventUnsubscribe[] = [];
    const eventTypeSet = new Set<string>();
    for (const subscription of subscriptions) {
        // console.log("muxEventSubscribe", subscription);
        if (subscription.handler == null) {
            return;
        }
        const id: string = crypto.randomUUID();
        let subjects = muxEventSubjects.get(subscription.eventType);
        if (subjects == null) {
            subjects = [];
            muxEventSubjects.set(subscription.eventType, subjects);
        }
        const subcont: MuxEventSubjectContainer = {
            id,
            handler: subscription.handler,
            scope: subscription.scope,
            source: subscription.source ?? subscription.handler,
        };
        subjects.push(subcont);
        unsubs.push({ id, eventType: subscription.eventType });
        eventTypeSet.add(subscription.eventType);
        // Name the leaking caller at the point it leaks, rather than leaving a
        // slow crash as the only evidence (#3482). Dedup above keeps the wire
        // payload bounded, but the subscriber list itself still grows, and
        // every entry pins a live handler closure.
        if (
            subjects.length >= SUBSCRIBER_LEAK_WARN_THRESHOLD &&
            !leakWarnedEventTypes.has(subscription.eventType)
        ) {
            leakWarnedEventTypes.add(subscription.eventType);
            console.warn(
                `[mps] ${subjects.length} live subscribers for "${subscription.eventType}" ` +
                    `(scope=${subscription.scope ?? "<all>"}) — this is almost certainly a ` +
                    `subscribe-without-unsubscribe leak. See issue #3482.`,
                new Error("subscriber leak stack").stack,
            );
        }
    }
    for (const eventType of eventTypeSet) {
        updateMuxEventSub(eventType);
    }
    return () => muxEventUnsubscribe(...unsubs);
}

function muxEventUnsubscribe(...unsubscribes: MuxEventUnsubscribe[]) {
    const eventTypeSet = new Set<string>();
    for (const unsubscribe of unsubscribes) {
        let subjects = muxEventSubjects.get(unsubscribe.eventType);
        if (subjects == null) {
            continue;
        }
        const idx = subjects.findIndex((s) => s.id === unsubscribe.id);
        if (idx === -1) {
            continue;
        }
        subjects.splice(idx, 1);
        if (subjects.length === 0) {
            muxEventSubjects.delete(unsubscribe.eventType);
        }
        eventTypeSet.add(unsubscribe.eventType);
    }

    for (const eventType of eventTypeSet) {
        updateMuxEventSub(eventType);
    }
}

/** The blocks whose output this window follows, with how many file subjects read each. srv sends a block's output
 *  only to a window that asked for that block (scope `block:<id>`); without this, every window got every block's
 *  output, read or not, and a window with many panes handled thousands of messages a minute for nobody. */
const followedBlocks = new Map<string, { subjects: number; stop: () => void }>();

function followBlockFile(zoneId: string): void {
    const followed = followedBlocks.get(zoneId);
    if (followed != null) {
        followed.subjects++;
        return;
    }
    const stop = onMuxEvent(
        "blockfile",
        (fileData) => fileSubjects.get(fileData.zoneid + "|" + fileData.filename)?.next(fileData),
        `block:${zoneId}`
    );
    followedBlocks.set(zoneId, { subjects: 1, stop });
}

function unfollowBlockFile(zoneId: string): void {
    const followed = followedBlocks.get(zoneId);
    if (followed == null || --followed.subjects > 0) return;
    followedBlocks.delete(zoneId);
    followed.stop();
}

function getFileSubject(zoneId: string, fileName: string): SubjectWithRef<WSFileEventData> {
    const subjectKey = zoneId + "|" + fileName;
    let subject = fileSubjects.get(subjectKey);
    if (subject == null) {
        subject = new Emitter<any>() as any;
        subject.refCount = 0;
        subject.release = () => {
            subject.refCount--;
            if (subject.refCount === 0) {
                subject.complete();
                fileSubjects.delete(subjectKey);
                unfollowBlockFile(zoneId);
            }
        };
        fileSubjects.set(subjectKey, subject);
        followBlockFile(zoneId);
    } else {
        // Another reader of a file the window already follows: ask srv again. The first ask may have been refused (sent before the
        // window's connection was proven), and a reader that finds the subject held would otherwise send nothing and wait for output
        // srv never pushes, however often its pane is reopened. The message carries the same scopes as before.
        updateMuxEventSub("blockfile");
    }
    subject.refCount++;
    return subject;
}

// Sysinfo and blockstats are droppable 1Hz telemetry. Dispatching them
// synchronously in the WebSocket onmessage task competes with xterm.js's
// rAF-scheduled canvas render in the same paint pass, causing a 1Hz jerk
// when backspace (or any held key) is generating rapid terminal echo.
// Deferring to a new macrotask lets the current frame's rAF + paint complete
// first; sysinfo DOM updates land in their own subsequent render pass.
const DEFERRED_EVENTS = new Set(["sysinfo", "blockstats"]);

/** Runs one subscriber and tells the slow-message log how long it took (ws-slow-handler.ts names the slowest). */
function runSubscriber(scont: MuxEventSubjectContainer, event: MuxEvent) {
    const start = performance.now();
    scont.handler(event);
    noteListenerTime(performance.now() - start, event.event, scont.scope, scont.source);
}

function dispatchToSubjects(event: MuxEvent) {
    const subjects = muxEventSubjects.get(event.event);
    if (subjects == null) return;
    for (const scont of subjects) {
        if (isBlank(scont.scope)) {
            runSubscriber(scont, event);
            continue;
        }
        if (event.scopes == null) continue;
        if (event.scopes.includes(scont.scope)) {
            runSubscriber(scont, event);
        }
    }
}

// The reveal animation runs 160 ms; output and telemetry arriving in it must not take a frame from it. They are
// held (nothing dropped) and drained after the cover leaves, in short slices so the newly shown tab's catch-up
// is spread across frames instead of landing in one long task right after the reveal.
const FADING_HELD_EVENTS = new Set(["blockfile", "blockstats", "sysinfo", "tool_chunk"]);
const HELD_DRAIN_BUDGET_MS = 6;
const heldEvents: MuxEvent[] = [];
let heldDrainTimer: ReturnType<typeof setTimeout> | null = null;
let cancelHeldWait: (() => void) | null = null;

function dispatchEventNow(event: MuxEvent): void {
    if (DEFERRED_EVENTS.has(event.event)) {
        setTimeout(() => dispatchToSubjects(event), 0);
        return;
    }
    // Single-object updates wait for the next frame (mos-update-queue.ts). Any other event may read what they carry, so
    // they are applied first, in arrival order; the output stream does not read them and leaves them pending.
    if (event.event !== MUX_OBJ_UPDATE_EVENT && !ORDER_INDEPENDENT_EVENTS.has(event.event)) flushPendingMuxUpdates();
    dispatchToSubjects(event);
}

function scheduleHeldDrain(): void {
    if (heldDrainTimer != null || heldEvents.length === 0) return;
    if (tabSwitchCoverFading()) {
        if (cancelHeldWait == null) {
            cancelHeldWait = whenTabSwitchCoverNotFading(() => {
                cancelHeldWait = null;
                scheduleHeldDrain();
            });
        }
        return;
    }
    heldDrainTimer = setTimeout(() => {
        heldDrainTimer = null;
        if (tabSwitchCoverFading()) {
            scheduleHeldDrain();
            return;
        }
        const started = performance.now();
        while (heldEvents.length > 0 && performance.now() - started < HELD_DRAIN_BUDGET_MS) {
            dispatchEventNow(heldEvents.shift()!);
        }
        if (heldEvents.length > 0) scheduleHeldDrain();
    }, 0);
}

function handleMuxEvent(event: MuxEvent) {
    noteSwitchActivity(event.event);
    // Hold while a backlog from the fade is still draining too, so streamed output stays in arrival order.
    if ((tabSwitchCoverFading() || heldEvents.length > 0) && FADING_HELD_EVENTS.has(event.event)) {
        heldEvents.push(event);
        scheduleHeldDrain();
        return;
    }
    dispatchEventNow(event);
}

/** Subscribes to an event srv publishes with a typed payload (mps-events.generated.ts):
 *  `data` is that payload, as its Rust type. A typed event must be subscribed this way, not
 *  with muxEventSubscribe (scripts/gen-mux-events.mjs --check). An event with no data is skipped,
 *  unless it carries none by design (isNoPayloadMuxEvent: its handler gets `null`). */
function onMuxEvent<K extends keyof MuxEventPayloads>(
    eventType: K,
    handler: (data: MuxEventPayloads[K], event: MuxEvent) => void,
    scope?: string
): () => void {
    return muxEventSubscribe({
        eventType,
        scope,
        source: handler,
        handler: (event) => {
            if (event.data != null) handler(event.data as MuxEventPayloads[K], event);
            else if (isNoPayloadMuxEvent(eventType)) handler(null as MuxEventPayloads[K], event);
        },
    });
}

export { getFileSubject, handleMuxEvent, muxEventSubscribe, mpsReconnectHandler, onMuxEvent };
