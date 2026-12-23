function () {
  // Copyright 2026, AgentMux Corp.
  // SPDX-License-Identifier: Apache-2.0
  //
  // Focus the field (`this`) and select what is in it, so inserted text replaces it. The text then goes to
  // whatever has the focus, not to this element, so this answers ok only when that is this field.
  if (!this.isConnected) return { error: "the element is gone from the page; take a new snapshot" };
  if (this.disabled || (this.matches && this.matches(":disabled"))) return { error: "the field is disabled" };
  if (this.readOnly) return { error: "the field is read-only" };
  if (typeof this.select !== "function" && !this.isContentEditable) {
    return { error: "this element can't be filled; click it, or fill the text field inside it" };
  }
  this.scrollIntoView({ block: "center", inline: "center" });
  this.focus();
  // In editable content the focus is on the editable block, not on an element inside it.
  const held = () => {
    const a = this.getRootNode().activeElement;
    return a === this || (!!this.isContentEditable && !!a && !!a.isContentEditable && a.contains(this));
  };
  if (!held() && this.isContentEditable) {
    let block = this;
    while (block.parentElement && block.parentElement.isContentEditable) block = block.parentElement;
    block.focus();
  }
  if (!held()) {
    return {
      error: "the field didn't take the focus: something may be in front of it (a dialog), or the page moved the focus elsewhere. Take a new snapshot",
    };
  }
  this.setAttribute("data-agentmux-filled", "1");
  if (typeof this.select === "function") {
    this.select();
  } else {
    const range = document.createRange();
    range.selectNodeContents(this);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  }
  return { ok: true };
}
