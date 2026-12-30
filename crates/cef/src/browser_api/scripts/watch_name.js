// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// How Watch (watch.rs) names an element: its id, else its tag, its first two classes and the nearest id around it. The sampler
// (watch.js) and the tracer (watch_trace.js) both use it, in two script worlds, so that their lines meet by name.
(function (el) {
    const attr = (e, key) => Element.prototype.getAttribute.call(e, key) || "";
    if (!el || el === window || el.nodeType === 9 || el === document.documentElement || el === document.scrollingElement) return "the page";
    if (el.nodeType !== 1) return "";
    const id = attr(el, "id");
    if (id) return "#" + id;
    const name = [String(el.localName), ...attr(el, "class").split(/\s+/).filter(Boolean).slice(0, 2)].join(".");
    for (let up = el.parentElement; up; up = up.parentElement) {
        const at = attr(up, "id");
        if (at) return name + " in #" + at;
    }
    return name;
})
