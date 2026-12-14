// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Does the page itself say it is still working? wait.rs evaluates this in the page for every look of an `idle`
// wait, as one expression; busy.test.mjs runs the same text.
//
// Busy is: a region marked aria-busy="true", or a progress bar or spinner a person can see that does not
// say how far it is (role=progressbar or <progress> with no value: the page's own "still loading" mark).
// A bar that gives its value (a usage meter, a determinate upload) is not taken for loading: it may stay on
// the page for good. A mark nobody can see (hidden, aria-hidden, no box, transparent) does not count.
(() => {
  if (document.querySelector('[aria-busy="true"]')) return true;
  const seen = (e) => {
    if (e.closest('[aria-hidden="true"], [hidden]')) return false;
    if (!e.getClientRects().length) return false;
    const r = e.getBoundingClientRect();
    if (!(r.width > 0 && r.height > 0)) return false;
    const s = getComputedStyle(e);
    return s.visibility !== "hidden" && s.display !== "none" && parseFloat(s.opacity) !== 0;
  };
  const indeterminate = (e) => (e.tagName === "PROGRESS" ? !e.hasAttribute("value") : e.getAttribute("aria-valuenow") === null);
  for (const e of document.querySelectorAll('[role="progressbar"], progress')) {
    if (indeterminate(e) && seen(e)) return true;
  }
  return false;
})()
