// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The parts of the page that scroll on their own around one element, nearest
// first: `this` when scroll.rs runs it on an element, else what is at `x`, `y`
// of the view, where the wheel is turned. `frame` says that point is in an
// iframe, which scrolls on its own and is not looked into. The answer is held
// by the caller, which reads the same elements again after the scroll, so this
// must stay one function expression; scrollers.test.mjs runs the same text.
//
// The page itself is left out (its place is known already), and so is a body
// whose overflow the browser applies to the page.
(function (x, y) {
  let el = this && this.nodeType === 1 ? this : null;
  if (!el) {
    el = document.elementFromPoint(x, y);
    for (let inner; el && el.shadowRoot && (inner = el.shadowRoot.elementFromPoint(x, y)) && inner !== el;) el = inner;
  }
  const frame = !!el && /^i?frame$/i.test(el.tagName);
  const root = document.documentElement;
  const visible = (v) => !v || v === "visible" || v === "clip";
  const page = (e) => {
    if (e === root || e === document.scrollingElement) return true;
    if (e !== document.body) return false;
    const s = getComputedStyle(root);
    return visible(s.overflowX) && visible(s.overflowY);
  };
  const scrolls = (overflow, size, box) => /^(auto|scroll|overlay)$/.test(overflow) && size > box + 1;
  const boxes = [];
  for (let e = el; e; e = e.assignedSlot || e.parentElement || e.getRootNode().host || null) {
    if (page(e)) continue;
    const s = getComputedStyle(e);
    if (scrolls(s.overflowY, e.scrollHeight, e.clientHeight) || scrolls(s.overflowX, e.scrollWidth, e.clientWidth)) boxes.push(e);
  }
  return { frame, boxes };
})
