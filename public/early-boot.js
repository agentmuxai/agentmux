// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Runs before first paint (index.html loads it as a classic, synchronous script from the
// page's own origin). It reads only query parameters the desktop host appends to a window's URL.

// Set --window-opacity before first paint so the translucent SCSS default
// (0.45) doesn't flash for window:transparent=false users.
// The host appends window_transparent=0|1 to the URL at launch time.
(function () {
    var t = new URLSearchParams(location.search).get("window_transparent");
    if (t === "0") {
        document.documentElement.style.setProperty("--window-opacity", "1");
    }
})();

// SPEC_PILLAR1_STEP4 Phase 4 — show the "Restoring session..." headline
// before first paint when this window was opened by the crash-reproject
// driver (reproject_from_snapshot / reproject_from_srv in
// crates/cef/src/commands/window/creation.rs append &restoring=1 to
// the URL; an interactive "New Window"/"New Subwindow" never does).
(function () {
    if (new URLSearchParams(location.search).get("restoring") === "1") {
        document.addEventListener("DOMContentLoaded", function () {
            var el = document.getElementById("startup-loading-headline");
            if (el) {
                el.style.display = "block";
            }
        });
    }
})();

// A start that takes a while must say so. The splash is a pulsing mark and no words, so a start that waits on a slow
// server (a first start on a fresh home, a busy machine) looks like a blank page, and a report of one has nothing to
// read. After a few seconds, if the splash is still up, it names what it is doing; after a longer wait it says what
// a person can do. It only adds words: nothing here changes how long the start waits or what it waits for. A window
// that is opened to restore a session has its own headline, and a pre-warmed pool window waits hidden, for hours.
(function () {
    var query = new URLSearchParams(location.search);
    if (query.get("restoring") === "1") return;
    // A pre-warmed window carries its mode in the address from the first load; the attribute below is set only after
    // the app has booted, which can be later than the first line.
    if (query.get("pool") === "1" || query.get("pane-pool") === "1") return;
    function say(text) {
        var splash = document.getElementById("startup-loading");
        var headline = document.getElementById("startup-loading-headline");
        if (!splash || !headline) return;
        if (splash.classList.contains("fading") || document.documentElement.hasAttribute("data-pool-window")) return;
        headline.textContent = text;
        headline.style.display = "block";
    }
    setTimeout(function () {
        say("Connecting to AgentMux\u2026");
    }, 3000);
    setTimeout(function () {
        say("Still connecting. If this stays, reload the page.");
    }, 15000);
})();

// A new floating window is shown once its page paints, which is before the app and the pane are there to take keys:
// what a person typed in that gap was dropped, for seconds on a busy computer. The keys are kept from here and typed
// into the pane's text field once it has the caret and can take them. A pane whose field cannot take them yet has
// data-typing-wait on an element around it, and fires agentmux:typing-ready on the window when it can.
(function () {
    var query = new URLSearchParams(location.search);
    // A pre-warmed window's page was loaded long before it got a pane.
    if (!query.get("floatingPaneId") || query.get("pane-pool") === "1") return;
    var kept = [];
    var giveUp = setTimeout(stop, 30000);

    function focusedField() {
        var el = document.activeElement;
        if (!el) return null;
        if (el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && /^(text|search|password|email|url|)$/.test(el.type))) return el;
        return el.closest('[contenteditable=""], [contenteditable="true"]') ? el : null;
    }
    /** The hidden input a pane holds the caret with while it has nothing to type into (block.tsx). */
    function isAnchor(el) {
        return el.classList.contains("dummy-focus");
    }
    /** The pane's own field, when it can take what was typed. */
    function ready(el) {
        return !!el && !!el.closest("[data-blockid]") && !isAnchor(el) && !el.closest("[data-typing-wait]") && !el.readOnly;
    }
    function stop() {
        kept = [];
        clearTimeout(giveUp);
        window.removeEventListener("keydown", onKey, true);
        document.removeEventListener("focusin", later, true);
        window.removeEventListener("agentmux:typing-ready", later);
    }
    function insert(text) {
        if (text) document.execCommand("insertText", false, text);
    }
    function pressEnter(el) {
        var init = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
        // Unhandled, it is a new line, as the key itself would be.
        if (el.dispatchEvent(new KeyboardEvent("keydown", init)) && el.tagName !== "INPUT") insert("\n");
        el.dispatchEvent(new KeyboardEvent("keyup", init));
    }
    function deliver() {
        var el = focusedField();
        if (!ready(el)) return;
        var keys = kept;
        stop();
        var text = "";
        keys.forEach(function (key) {
            if (key !== "Enter") {
                text += key;
                return;
            }
            insert(text);
            text = "";
            pressEnter(el);
        });
        insert(text);
    }
    function later() {
        setTimeout(deliver, 0);
    }
    function onKey(e) {
        var field = focusedField();
        // The pane can take keys: what was kept goes in first, and this key follows by itself.
        if (ready(field)) return deliver();
        // Typing somewhere else, such as a prompt over the pane: theirs to type, and nothing kept belongs there.
        if (field && !field.closest("[data-blockid]")) return stop();
        var at = document.activeElement;
        if (at && /^(BUTTON|A|SELECT|INPUT)$/.test(at.tagName) && !field) return;
        if (e.key === "Escape") {
            kept = [];
            return;
        }
        if (e.isComposing || e.keyCode === 229) return;
        if ((e.ctrlKey || e.metaKey || e.altKey) && !e.getModifierState("AltGraph")) return;
        if (e.key === "Backspace") kept.pop();
        else if (e.key === "Enter" || Array.from(e.key).length === 1) kept.push(e.key);
        else return;
        // A field that cannot take the key yet must not get it too, or it would be typed twice. With no such field
        // the key goes on: a pane with nothing to type into has shortcuts of its own.
        if (!field || isAnchor(field)) return;
        e.preventDefault();
        e.stopImmediatePropagation();
    }

    window.addEventListener("keydown", onKey, true);
    document.addEventListener("focusin", later, true);
    window.addEventListener("agentmux:typing-ready", later);
})();
