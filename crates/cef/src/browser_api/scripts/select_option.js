function (want) {
  // Copyright 2026, AgentMux Corp.
  // SPDX-License-Identifier: Apache-2.0
  //
  // Choose an option of a native <select> (`this`) by its label or value.
  if (!this.isConnected) return { error: "the element is gone from the page; take a new snapshot" };
  if (this.tagName !== "SELECT") return { error: "not a <select>; click the control to open it, then click the option" };
  if (this.disabled || this.matches(":disabled")) return { error: "the dropdown is disabled" };
  const w = String(want).trim().toLowerCase();
  const opts = Array.from(this.options);
  const hit = opts.find(o => o.label.trim().toLowerCase() === w || o.text.trim().toLowerCase() === w)
    || opts.find(o => o.value.toLowerCase() === w);
  if (!hit) return { error: "no option " + JSON.stringify(want) + "; options: " + JSON.stringify(opts.slice(0, 40).map(o => o.label.trim() || o.value)) };
  if (hit.disabled || hit.matches(":disabled")) return { error: "that option is disabled" };
  // By index, not value: two options can share a value, and setting the
  // value would pick the first of them, not the one matched by its label.
  this.selectedIndex = opts.indexOf(hit);
  if (this.selectedOptions[0] !== hit) return { error: "the page didn't take that option" };
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return { ok: true };
}
