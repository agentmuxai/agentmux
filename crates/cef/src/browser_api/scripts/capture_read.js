function (attr) {
  const el = this.nodeType === 1 ? this : this.parentElement;
  const field = !!el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA") && el === this;
  const v = field ? String(this.value == null ? "" : this.value) : String(this.textContent || "");
  const filled = "[" + attr + "]:not([" + attr + "='captured'])";
  const marked = !!el && (el.matches(filled) || (el.isContentEditable === true && !!el.closest(filled)) ||
    (!field && !!el.querySelector(filled + "[contenteditable]")));
  return { value: v.trim(), field, marked };
}
