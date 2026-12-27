// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Watch's sampler (watch.rs): from when it is run until `stop`, what in the page scrolled, changed size, was moved or took the
// focus, how often and between which values. It runs in a script world of its own, writes nothing in the page and answers
// element names and numbers only.
(function (nameOf, MAX_ELEMENTS, MAX_LINES) {
    const began = performance.now();
    let frames = 0;
    let hidden = document.visibilityState !== "visible";
    let raf = 0;
    const tick = () => {
        frames++;
        raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);

    // One value over time: how often it changed, its ends, and how often it turned back.
    const note = (map, key, value, at) => {
        const v = Math.round(value * 10) / 10;
        const a = map.get(key);
        if (!a) return void map.set(key, { n: 0, min: v, max: v, last: v, way: 0, turns: 0, at: [] });
        if (a.last === v) return;
        const way = Math.sign(v - a.last);
        if (a.way && way !== a.way) a.turns++;
        Object.assign(a, { n: a.n + 1, min: Math.min(a.min, v), max: Math.max(a.max, v), last: v, way });
        if (a.at.at(-1) !== at) a.at.push(at);
    };
    const axes = (all, el) => {
        if (!all.has(el)) all.set(el, new Map());
        return all.get(el);
    };

    const scrolls = new Map();
    const placed = (el) => {
        const of = axes(scrolls, el);
        note(of, "top", el.scrollTop, frames);
        note(of, "left", el.scrollLeft, frames);
    };
    const onScroll = (e) => {
        const el = e.target === document ? document.scrollingElement : e.target;
        if (el) placed(el);
    };
    document.addEventListener("scroll", onScroll, { capture: true, passive: true });

    const sizes = new Map();
    const resize = new ResizeObserver((entries) => {
        for (const e of entries) {
            const box = e.borderBoxSize?.[0];
            if (!box) continue;
            const of = axes(sizes, e.target);
            note(of, "height", box.blockSize, frames);
            note(of, "width", box.inlineSize, frames);
        }
    });
    // The elements that are followed. One that is gone gives its place back, unless there is something to tell of it.
    const followed = new Set();
    const away = new Set();
    let many = false;
    const watch = (root) => {
        const list = [root, ...root.querySelectorAll("*")];
        for (const el of list) {
            if (el.nodeType !== 1) continue;
            if (followed.has(el)) {
                if (away.delete(el)) resize.observe(el);
                continue;
            }
            if (followed.size >= MAX_ELEMENTS) {
                many = true;
                continue;
            }
            followed.add(el);
            resize.observe(el);
            // Where it is now, so that the first scroll is measured from there.
            if (el.scrollHeight > el.clientHeight || el.scrollWidth > el.clientWidth) placed(el);
        }
    };
    watch(document.documentElement);
    const hasChanged = (el) => [scrolls, sizes].some((all) => [...(all.get(el)?.values() ?? [])].some((a) => a.n > 0));
    const gone = (root) => {
        for (const el of [root, ...root.querySelectorAll("*")]) {
            if (!followed.has(el)) continue;
            // Or the browser would tell it as one that shrank to nothing.
            resize.unobserve(el);
            if (hasChanged(el)) away.add(el);
            else for (const all of [followed, scrolls, sizes]) all.delete(el);
        }
    };
    const added = new MutationObserver((list) => {
        // What was only put elsewhere is in the page again by now.
        for (const m of list) for (const el of m.removedNodes) if (el.nodeType === 1 && !el.isConnected) gone(el);
        for (const m of list) for (const el of m.addedNodes) if (el.nodeType === 1 && el.isConnected) watch(el);
    });
    added.observe(document, { childList: true, subtree: true });

    const moves = new Map();
    const shift = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
            for (const { node, previousRect: a, currentRect: b } of entry.sources ?? []) {
                if (node?.nodeType !== 1 || !a.width || !b.width) continue;
                const m = moves.get(node) ?? { n: 0, by: 0 };
                m.n++;
                m.by = Math.max(m.by, Math.round(Math.hypot(b.x - a.x, b.y - a.y)));
                moves.set(node, m);
            }
        }
    });
    try {
        shift.observe({ type: "layout-shift", buffered: false });
    } catch {
        // A page the browser reports no moves for.
    }

    const focus = new Map();
    const onFocus = (e) => focus.set(e.target, (focus.get(e.target) ?? 0) + 1);
    document.addEventListener("focusin", onFocus, true);
    const onShown = () => {
        if (document.visibilityState !== "visible") hidden = true;
    };
    document.addEventListener("visibilitychange", onShown);

    // A box that grows makes the boxes around it grow, and a box that is squeezed squeezes what is in it. Of elements that
    // changed in the same frames, the innermost are told; when that is more than a few, the outermost.
    const telling = (els) => {
        const has = (a, b) => a !== b && a.contains(b);
        const inner = els.filter((e) => !els.some((o) => has(e, o)));
        return inner.length <= 3 ? inner : els.filter((e) => !els.some((o) => has(o, e)));
    };
    const lines = (all, key) =>
        [...all].flatMap(([el, of]) => [...of].filter(([, a]) => a.n > 0).map(([axis, a]) => ({ el, [key]: axis, n: a.n, min: a.min, max: a.max, turns: a.turns, at: a.at.join() })));
    // The busiest first, elements that share a name told by how many they are.
    const told = (list) => {
        const by = new Map();
        for (const { el, at: _, ...l } of list.sort((a, b) => b.n - a.n)) {
            const key = nameOf(el) + "|" + (l.axis ?? "");
            const first = by.get(key);
            if (first) first.same++;
            else by.set(key, { name: nameOf(el), ...l, same: 1 });
        }
        const out = [...by.values()];
        return { list: out.slice(0, MAX_LINES), more: Math.max(0, out.length - MAX_LINES) };
    };

    window.agentmuxWatch = {
        stop() {
            cancelAnimationFrame(raf);
            document.removeEventListener("scroll", onScroll, { capture: true });
            document.removeEventListener("focusin", onFocus, true);
            document.removeEventListener("visibilitychange", onShown);
            for (const o of [resize, added, shift]) o.disconnect();
            delete window.agentmuxWatch;
            const groups = new Map();
            for (const l of lines(sizes, "axis")) {
                const key = l.axis + ":" + l.at;
                groups.set(key, [...(groups.get(key) ?? []), l]);
            }
            const changed = [...groups.values()].flatMap((g) => {
                const keep = new Set(telling(g.map((l) => l.el)));
                return g.filter((l) => keep.has(l.el));
            });
            return {
                ms: Math.round(performance.now() - began),
                frames,
                hidden,
                many,
                scrolls: told(lines(scrolls, "axis")),
                sizes: told(changed),
                moves: told([...moves].map(([el, m]) => ({ el, ...m }))),
                focus: told([...focus].map(([el, n]) => ({ el, n }))),
            };
        },
    };
    return true;
})
