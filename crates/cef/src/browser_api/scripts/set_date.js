function (v) {
  // Copyright 2026, AgentMux Corp.
  // SPDX-License-Identifier: Apache-2.0
  //
  // Set a native date or time input's value (already in its format, `dates::to_input_value`) and fire
  // input/change: its segments read key events, not inserted text, so typing can't fill it.
  if (!this.isConnected) return { error: "the element is gone from the page; take a new snapshot" };
  if (this.disabled || (this.matches && this.matches(":disabled"))) return { error: "the field is disabled" };
  if (this.readOnly) return { error: "the field is read-only" };
  this.scrollIntoView({ block: "center", inline: "center" });
  this.focus();
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(this, v);
  this.setAttribute("data-agentmux-filled", "1");
  this.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  this.dispatchEvent(new Event("change", { bubbles: true }));
  return { ok: true };
}
