function () {
  // locate.rs splices this file in as NEAREST_CONTROL; nearest_control.test.mjs runs the same text.
  const up = (n) => n.parentElement || (n.getRootNode && n.getRootNode().host) || null;
  const ROLES = ["button", "link", "checkbox", "radio", "switch", "tab", "menuitem", "menuitemcheckbox",
    "menuitemradio", "option", "combobox", "textbox", "searchbox", "slider", "spinbutton", "treeitem"];
  const TAGS = ["BUTTON", "SELECT", "TEXTAREA", "SUMMARY", "OPTION", "LABEL"];
  const usable = (e) => {
    const t = e.tagName;
    if (t === "A") return e.hasAttribute("href");
    if (t === "INPUT") return String(e.type).toLowerCase() !== "hidden";
    if (TAGS.includes(t)) return true;
    if (ROLES.includes((e.getAttribute("role") || "").toLowerCase())) return true;
    if (e.getAttribute("contenteditable") !== null && e.isContentEditable) return true;
    if (e.hasAttribute("onclick")) return true;
    const stop = e.getAttribute("tabindex");
    return stop !== null && Number(stop) >= 0;
  };
  const start = this.nodeType === 1 ? this : up(this);
  for (let n = start, d = 0; n && d < 12; n = up(n), d++) {
    if (usable(n)) return n;
  }
  const pointer = (e) => getComputedStyle(e).cursor === "pointer";
  if (start && pointer(start)) {
    let best = start;
    for (let n = up(start), d = 0; n && d < 4 && pointer(n); n = up(n), d++) {
      if (n === n.ownerDocument.body || n === n.ownerDocument.documentElement) break;
      best = n;
    }
    if (best !== start.ownerDocument.body) return best;
  }
  // A tick box the page draws itself: the point is on a plain element (the drawn box) beside or around a
  // visually hidden checkbox or radio. The input is the control when it is the only one in the first few
  // elements around the point (never the whole page); `check` and `click` then click what stands for it
  // (click_point.js).
  for (let n = start, d = 0; n && d < 3 && n.querySelectorAll; n = up(n), d++) {
    if (n === n.ownerDocument.body || n === n.ownerDocument.documentElement) break;
    const inputs = n.querySelectorAll("input[type=checkbox], input[type=radio]");
    if (inputs.length === 1) return inputs[0];
    if (inputs.length > 1) break;
  }
  return null;
}
