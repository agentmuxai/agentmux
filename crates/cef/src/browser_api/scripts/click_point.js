function () {
  // Where to click the element (`this`), in the page's CSS pixels, after scrolling it into view; or why a click
  // can't land (docs/specs/SPEC_BROWSER_PANE_AGENT_ZOOM_2026_11_10.md §4). Run in the element's own frame.
  const doc = this.ownerDocument;
  const win = doc.defaultView;
  const hint = " (try Browser zoom: fit, or factor 0.5)";
  // A checkbox or radio is often drawn by the page, not by the input: the input is display: none, or visually
  // hidden (a box of a pixel, clipped, transparent under something else), and a label or a wrapper is the
  // box a person sees and clicks. `standIn` is that shown thing: the input's label, else the nearest shown
  // element around it (up to three levels) that holds no other checkbox, radio or file input.
  const choice = this.tagName === "INPUT" && /^(checkbox|radio)$/i.test(this.type);
  const shown = e => {
    if (e.getClientRects().length === 0) return false;
    const r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  const standIn = () => {
    const label = Array.from(this.labels || []).find(shown);
    if (label) return label;
    let p = this.parentElement;
    for (let d = 0; p && d < 3 && p !== doc.body && p !== doc.documentElement; p = p.parentElement, d++) {
      if (!shown(p)) continue;
      const others = p.querySelectorAll ? p.querySelectorAll("input[type=checkbox], input[type=radio], input[type=file]") : [];
      if (others.length <= 1) return p;
      return null;
    }
    return null;
  };
  // Tells the watch (click_watch.js) what a click at the chosen point is expected to reach besides the element.
  const expect = (within, exact) => {
    const watch = win.__amxClickWatch;
    if (watch) Object.assign(watch, { within, exact });
  };
  // A point on `box` where `box` itself is hit, not a link, button or field inside it.
  const clickOn = box => {
    box.scrollIntoView({ block: "center", inline: "center" });
    const clear = (x, y) => {
      const at = doc.elementFromPoint(x, y);
      if (!at || !box.contains(at)) return false;
      for (let n = at; n && n !== box; n = n.parentElement) {
        if (n.matches("a[href], button, select, textarea, input, [role=button], [role=link]")) return false;
      }
      return true;
    };
    for (const el of [box, ...(box.querySelectorAll ? box.querySelectorAll("*") : [])]) {
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) continue;
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      if (clear(x, y)) { expect(box, null); return { x, y }; }
    }
    return { error: "what stands for this checkbox (its label) is covered by something else; ask the user to tick it" };
  };
  if (choice && this.getClientRects().length === 0) {
    const box = standIn();
    if (!box) return { error: "the element is not visible: it has no box (display: none) and no label or wrapper that is shown" };
    return clickOn(box);
  }
  const direct = () => {
    this.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const rect = this.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) {
      // No box at all means it or something around it is display: none; a box of no size is a 0 x 0 element.
      let why = "it is 0 x 0 on the page";
      if (this.getClientRects().length === 0) {
        why = "it or something around it is not displayed (display: none)";
        for (let p = this; p && p.nodeType !== 9; p = p.parentNode || p.host) {
          const s = p.tagName ? win.getComputedStyle(p) : null;
          if (s && s.display === "none") {
            why = (p === this ? "it is" : "it is inside something that is") + " not displayed (display: none)";
            break;
          }
        }
      }
      return { error: "the element is not visible: " + why };
    }
    const vw = win.innerWidth, vh = win.innerHeight;
    // No viewport to measure against (a frame with no size yet): the centre, as before.
    if (!(vw > 0 && vh > 0)) return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    // A line or a sub-pixel box is a target one pixel wide or tall, so being inside the view is what counts.
    const grow = (lo, hi) => (hi - lo >= 1 ? [lo, hi] : [(lo + hi) / 2 - 0.5, (lo + hi) / 2 + 0.5]);
    const [left, right] = grow(rect.left, rect.right);
    const [top, bottom] = grow(rect.top, rect.bottom);
    const r = { left, right, top, bottom };

    // The part a click can reach: inside the viewport and inside every ancestor that clips it.
    const cut = (box, c, byX, byY) => ({
      left: byX ? Math.max(box.left, c.left) : box.left,
      right: byX ? Math.min(box.right, c.right) : box.right,
      top: byY ? Math.max(box.top, c.top) : box.top,
      bottom: byY ? Math.min(box.bottom, c.bottom) : box.bottom,
    });
    const empty = b => b.right <= b.left || b.bottom <= b.top;
    const inView = cut(r, { left: 0, top: 0, right: vw, bottom: vh }, true, true);
    let box = inView;
    let clipper = null;
    // What clips an element depends on how it is placed: a fixed one is clipped by no ancestor (unless one
    // transforms), an absolute one only by its containing block and what is outside it. The page's own root
    // and body are the viewport, which is already applied.
    let placed = win.getComputedStyle(this).position;
    for (let p = this.parentElement; p && p !== doc.body && p !== doc.documentElement && !empty(box); p = p.parentElement) {
      const s = win.getComputedStyle(p);
      const makesBlock = s.transform !== "none" || s.perspective !== "none" || s.filter !== "none";
      if (placed === "fixed" && !makesBlock) continue;
      if (placed === "absolute" && s.position === "static" && !makesBlock) continue;
      placed = s.position;
      const byX = s.overflowX !== "visible", byY = s.overflowY !== "visible";
      if (!byX && !byY) continue;
      const next = cut(box, p.getBoundingClientRect(), byX, byY);
      if (empty(next)) clipper = p;
      box = next;
    }

    // The page's own words in an answer are the host's to mask (a secret the page shows once) and shorten:
    // they leave here whole, between \u0001 and \u0002 (`tidy_click_error` in act.rs).
    const name = el => {
      const text = ((el.getAttribute && el.getAttribute("aria-label")) || el.innerText || el.textContent || "").trim().replace(/\s+/g, " ");
      return "<" + el.tagName.toLowerCase() + (text ? ' "\u0001' + text.slice(0, 400) + '\u0002"' : "") + ">";
    };
    if (empty(box)) {
      if (clipper) return { error: "not clicked: " + name(this) + " is cut off by " + name(clipper) + ", which clips it and can't be scrolled to it" + hint };
      const dx = r.right <= 0 ? -r.right : r.left >= vw ? r.left - vw : 0;
      const dy = r.bottom <= 0 ? -r.bottom : r.top >= vh ? r.top - vh : 0;
      return { error: "not clicked: " + name(this) + " is outside the visible area by " + Math.round(Math.max(dx, dy)) + " px" + hint };
    }

    // Is the thing a click lands on the target, or part of it (or what it is part of)? The walk goes up the
    // tree the page is drawn from: a node a component slots into its shadow tree (a button's label span, under
    // a button the page keeps in its shadow root) is part of what it is slotted into.
    const within = (n, anc) => {
      for (let x = n; x; x = x.assignedSlot || x.parentNode || x.host) if (x === anc) return true;
      return false;
    };
    const labels = Array.from(this.labels || []);
    // What the page names as the target's label with aria-labelledby is the target's own words, drawn apart from it.
    const namedBy = (this.getAttribute && this.getAttribute("aria-labelledby") || "").split(/\s+/).filter(Boolean)
      .map(id => (this.getRootNode ? this.getRootNode() : doc).getElementById && (this.getRootNode ? this.getRootNode() : doc).getElementById(id))
      .filter(Boolean);
    // A <label> is related to the control it names: nested (already caught by within(at, this)) or by `for`, a
    // sibling the DOM walk above can't see. `.control` is the one standard way to ask either direction (HTML
    // Living Standard, HTMLLabelElement.control); a ref on the label itself must still name its own input, not
    // treat it as an unrelated thing covering the label.
    const myControl = this.tagName === "LABEL" ? this.control : null;
    const related = at => within(at, this) || within(this, at) || labels.some(l => within(at, l)) || namedBy.some(l => within(at, l)) || (myControl && within(at, myControl));
    const hit = (x, y) => {
      let at = doc.elementFromPoint(x, y);
      while (at && at.shadowRoot) {
        const inner = at.shadowRoot.elementFromPoint(x, y);
        if (!inner || inner === at) break;
        at = inner;
      }
      return at;
    };
    const cx = (box.left + box.right) / 2, cy = (box.top + box.bottom) / 2;
    const dw = (box.right - box.left) / 4, dh = (box.bottom - box.top) / 4;
    const points = [[cx, cy], [cx - dw, cy - dh], [cx + dw, cy - dh], [cx - dw, cy + dh], [cx + dw, cy + dh]];
    // Why a person can't see `n` (or null when they can): a click at a point it holds lands on it all the same, because
    // hit-testing ignores opacity and a hidden panel's overflow, so the answer says so instead of "covered by".
    const unseen = n => {
      for (let x = n; x; x = x.parentNode || x.host) {
        const s = x.nodeType === 1 || x.tagName ? win.getComputedStyle(x) : null;
        if (s && s.visibility === "hidden") return "visibility: hidden";
        if (s && parseFloat(s.opacity) === 0) return "opacity 0";
        if (x.hasAttribute && x.hasAttribute("hidden")) return "hidden";
        if (x.getAttribute && x.getAttribute("role") === "tabpanel" && x.getAttribute("aria-hidden") === "true") return "in a tab panel that is not showing";
      }
      return null;
    };
    let covering = null;
    let unseenCover = null;
    for (const [x, y] of points) {
      const at = hit(x, y);
      if (at && related(at)) { expect(null, at); return { x, y }; }
      if (!at) continue;
      if (unseen(at)) unseenCover = unseenCover || at;
      else covering = covering || at;
    }
    if (covering) return { error: "not clicked: " + name(this) + " is covered by " + name(covering) + hint };
    if (unseenCover) {
      return {
        error: "not clicked: " + name(this) + " is covered by " + name(unseenCover) + ", which nobody can see (" + unseen(unseenCover) +
          ") but which still takes the mouse: a click there would land on it, not on the target. Focus the target (Browser focus) and press Enter or Space (Browser key) instead",
      };
    }
    return { error: "not clicked: nothing at " + name(this) + " takes a click" + hint };
  };
  const got = direct();
  if (!(choice && got && got.error)) return got;
  // The input has a box but the click can't land on it (a visually hidden input: a pixel wide, clipped, or
  // covered by what draws the box): click what stands for it, which toggles it the way a person's click does.
  const box = standIn();
  const via = box ? clickOn(box) : null;
  return via && !via.error ? via : got;
}
