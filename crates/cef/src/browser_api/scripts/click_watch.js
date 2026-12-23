function (guard) {
  // Before a click on the element (`this`): is its page being shown, and start counting the mouse events that
  // reach its window, so the host can tell a click the element took from one the page never received (a page that
  // is not shown, say a minimized window, is sent the events and does nothing with them) or one that landed
  // elsewhere. With `guard`, a click that starts elsewhere is stopped here, before the page acts on it. Run in the
  // element's own frame, in the isolated world: the page's scripts can't see this window object's extra property.
  const doc = this.ownerDocument;
  const win = doc.defaultView;
  if (doc.visibilityState === "hidden") return { hidden: true };
  // Shown, but the page's own window has no size (a pane squeezed to nothing, or laid out before it had a tab to be
  // in): nothing is laid out in it and no click can land. A frame is measured by the page's own window, not its own.
  if (win === win.top && !(win.innerWidth >= 1 && win.innerHeight >= 1)) {
    return { hidden: false, unsized: true, width: win.innerWidth, height: win.innerHeight };
  }
  if (win.__amxClickWatch) win.__amxClickWatch.stop();
  const types = ["pointerdown", "mousedown", "pointerup", "mouseup", "click"];
  // The element's own: itself, its labels, what names it, and the control of a label.
  const root = this.getRootNode ? this.getRootNode() : null;
  const byId = id => (root && root.getElementById ? root.getElementById(id) : null);
  const namedBy = ((this.getAttribute && this.getAttribute("aria-labelledby")) || "").split(/\s+/).filter(Boolean).map(byId);
  const own = [this, ...Array.from(this.labels || []), ...namedBy, this.tagName === "LABEL" ? this.control : null].filter(Boolean);
  // An event from a closed shadow tree shows only the tree's host here.
  const hosts = [];
  for (let r = root; r && r.host; r = r.host.getRootNode && r.host.getRootNode()) hosts.push(r.host);
  const words = { A: "a link", BUTTON: "a button", INPUT: "a field", TEXTAREA: "a field", SELECT: "a list",
    LABEL: "a field's label", IMG: "an image", IFRAME: "a frame", CANVAS: "a canvas", HTML: "the page's background",
    BODY: "the page's background" };
  // `within` and `exact` are set by click_point.js: what stands for the element, and what the measured point hit.
  const watch = { seen: 0, stray: 0, held: false, hit: null, within: null, exact: null, until: Date.now() + 10000 };
  const onElement = path => own.some(n => path.includes(n)) || (watch.within && path.includes(watch.within)) ||
    (!!path[0] && (path[0] === watch.exact || hosts.includes(path[0])));
  const on = e => {
    // A watch nobody came back for must not go on holding clicks.
    if (Date.now() > watch.until) return watch.stop();
    if (e.isTrusted === false) return;
    const path = e.composedPath ? e.composedPath() : [e.target];
    if (onElement(path)) { watch.seen += 1; return; }
    watch.stray += 1;
    watch.hit = watch.hit || words[path[0] && path[0].tagName] || "another element";
    if (guard && watch.seen === 0) {
      watch.held = true;
      e.preventDefault();
      e.stopImmediatePropagation();
    }
  };
  for (const t of types) win.addEventListener(t, on, true);
  watch.stop = () => { for (const t of types) win.removeEventListener(t, on, true); };
  win.__amxClickWatch = watch;
  return { hidden: false };
}
