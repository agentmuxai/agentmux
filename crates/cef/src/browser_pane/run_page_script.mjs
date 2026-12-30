// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// For the tests of the page scripts the host injects: runs one as the page would, on a stand-in window, and ends what
// it started. A page takes its timers and observers with it when it goes; a test has to do that itself, or one fires
// after the test's page is gone ("document is not defined") and fails a run whose tests all passed.

const timeouts = new Set();
const intervals = new Set();
const observers = new Set();

class Observer extends MutationObserver {
    constructor(callback) {
        super(callback);
        observers.add(this);
    }
}

// Looked up when the script calls them, so a test's fake timers apply.
const later = (ids, start) => (...args) => {
    const id = globalThis[start](...args);
    ids.add(id);
    return id;
};
const setTimeoutKept = later(timeouts, "setTimeout");
const setIntervalKept = later(intervals, "setInterval");

export function runPageScript(script, win) {
    new Function("window", "setTimeout", "setInterval", "MutationObserver", script)(win, setTimeoutKept, setIntervalKept, Observer);
}

/** Ends every timer and observer of the scripts run so far. Call it after each test, before real timers come back. */
export function stopPageScripts() {
    for (const observer of observers) observer.disconnect();
    for (const id of timeouts) globalThis.clearTimeout(id);
    for (const id of intervals) globalThis.clearInterval(id);
    observers.clear();
    timeouts.clear();
    intervals.clear();
}
