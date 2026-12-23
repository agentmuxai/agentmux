// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Choose an option of a native <select> by its label or value. act.rs sends this file to the page as the
// function it calls on the element, so it must stay one function expression; select_option.test.mjs runs the
// same text. A label (or value) that two options have chooses neither: "A" under two groups is two answers.
function (want) {
  if (this.isConnected === false) return { error: "the element is gone from the page; take a new snapshot" };
  if (this.tagName !== "SELECT") return { error: "not a <select>; click the control to open it, then click the option" };
  if (this.disabled || this.matches(":disabled")) return { error: "the dropdown is disabled" };
  const w = String(want).trim().toLowerCase();
  const opts = Array.from(this.options);
  let named = opts.filter((o) => o.label.trim().toLowerCase() === w || o.text.trim().toLowerCase() === w);
  if (!named.length) named = opts.filter((o) => o.value.toLowerCase() === w);
  if (!named.length) return { error: "no option " + JSON.stringify(want) + "; options: " + JSON.stringify(opts.slice(0, 40).map((o) => o.label.trim() || o.value)) };
  const hits = named.filter((o) => !(o.disabled || o.matches(":disabled")));
  if (!hits.length) return { error: "that option is disabled" };
  if (hits.length > 1) {
    const groups = hits.map((o) => (o.parentElement && o.parentElement.tagName === "OPTGROUP" ? o.parentElement.label : "no group"));
    return { error: hits.length + " options are " + JSON.stringify(want) + ", in groups " + JSON.stringify(groups) + ", so none was chosen; choose by value: " + JSON.stringify(hits.map((o) => o.value)) };
  }
  const hit = hits[0];
  // By index, not value: two options can share a value, and setting the
  // value would pick the first of them, not the one matched by its label.
  this.selectedIndex = opts.indexOf(hit);
  if (this.selectedOptions[0] !== hit) return { error: "the page didn't take that option" };
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return { ok: true };
}
