// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Is `t`, which has_text.js just found in this frame, only in the page's
// navigation (a menu, the page's own header)? wait.rs runs this in the same
// isolated world and says so in its answer: a word that is also in the menu is
// there before the page's content is. It must stay one function expression;
// only_in_nav.test.mjs runs the same text.
//
// Elements that may hold a secret the page shows once (has_text.js's zones) are
// left out whatever they hold, so the answer never depends on what is in one.
((t) => {
  const NAV = "nav, header, [role=navigation], [role=banner]";
  // A header inside one of these is that part's heading, not the page's.
  const PART = "article, main, section, aside, dialog, [role=main], [role=dialog]";
  const zones = new Set(document.querySelectorAll("[data-agentmux-vault], code, pre, kbd, samp"));
  for (const b of document.querySelectorAll("button, a, [role=button]")) {
    const name = `${b.textContent || ""} ${b.getAttribute("aria-label") || ""} ${b.getAttribute("title") || ""}`.toLowerCase();
    if (!name.includes("copy")) continue;
    let c = b.parentElement;
    for (let i = 0; c && c.children.length <= 1 && i < 4; i++) c = c.parentElement;
    if (c && c !== document.body) zones.add(c);
  }
  const above = (el, sel) => (el.parentElement ? el.parentElement.closest(sel) : null);
  const inNav = (el) => {
    for (let n = el.closest(NAV); n; n = above(n, NAV)) {
      if (n.tagName !== "HEADER" || n.hasAttribute("role") || !above(n, PART)) return true;
    }
    return false;
  };
  const inZone = (el) => {
    for (let e = el; e; e = e.parentElement) if (zones.has(e)) return true;
    return false;
  };
  const shown = (el) => {
    const s = getComputedStyle(el);
    return s.visibility === "visible" && (s.display === "contents" || el.getClientRects().length > 0);
  };
  // Spaces and capitals are the page's styling: has_text.js reads them as drawn, a text node has them as written.
  const plain = (s) => s.replace(/\s+/g, "").toLowerCase();
  const wanted = plain(t);
  if (!wanted || !document.body) return false;
  let nav = "", rest = "";
  const walk = document.createTreeWalker(document.body, 4 /* text */);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const el = n.parentElement;
    if (!el || !n.data.trim() || inZone(el) || !shown(el)) continue;
    if (inNav(el)) nav += plain(n.data);
    else rest += plain(n.data);
  }
  return nav.includes(wanted) && !rest.includes(wanted);
})
