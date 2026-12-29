// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The demo sits in a frame on a web page. A browser hands a scroll the frame can't use on to the
// page around it, so the page slides away under someone working in the demo. These listeners keep
// the wheel and the middle button's autoscroll here: they are cancelled only when nothing under
// the pointer can take them, so scrolling inside a pane works as before.

/** Whether `element` itself can scroll further towards (dx, dy); with no direction, at all. */
function scrolls(element: Element, win: Window, dx: number, dy: number): boolean {
    const root = element === element.ownerDocument.documentElement;
    const style = win.getComputedStyle(element);
    const allows = (overflow: string): boolean =>
        root ? overflow !== "hidden" && overflow !== "clip" : /auto|scroll|overlay/.test(overflow);
    const axis = (delta: number, position: number, size: number, content: number): boolean => {
        if (content - size < 1) return false;
        if (delta === 0) return dx === 0 && dy === 0;
        return delta < 0 ? position > 0 : position + size < content - 0.5;
    };
    return (
        (allows(style.overflowY) && axis(dy, element.scrollTop, element.clientHeight, element.scrollHeight)) ||
        (allows(style.overflowX) && axis(dx, element.scrollLeft, element.clientWidth, element.scrollWidth))
    );
}

/** Whether anything from `target` outwards can take the scroll. */
export function canScroll(target: EventTarget | null, win: Window, dx = 0, dy = 0): boolean {
    let element = target as Element | null;
    while (element && element.nodeType === 1) {
        if (scrolls(element, win, dx, dy)) return true;
        element = element.parentElement;
    }
    return false;
}

/** Keep wheel and middle-button scrolling inside the demo. Returns its cleanup. */
export function installScrollLock(win: Window = window): () => void {
    const onWheel = (event: WheelEvent): void => {
        // A pane that scrolls itself (the terminal, the editor) has already taken it, and ctrl+wheel is zoom.
        if (event.defaultPrevented || event.ctrlKey) return;
        if (!canScroll(event.target, win, event.deltaX, event.deltaY)) event.preventDefault();
    };
    const onMouseDown = (event: MouseEvent): void => {
        // Button 1 starts autoscroll. Middle click still reaches the app (closing a tab).
        if (event.button === 1 && !canScroll(event.target, win)) event.preventDefault();
    };
    win.addEventListener("wheel", onWheel, { passive: false });
    win.addEventListener("mousedown", onMouseDown);
    return () => {
        win.removeEventListener("wheel", onWheel);
        win.removeEventListener("mousedown", onMouseDown);
    };
}
