// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The demo page's fixed honesty bar and its small host-level notes. Both live outside the
// app's tree as plain DOM nodes, so no app state or route can hide them.

export const DEMO_BANNER_TEXT = "DEMO DATA — preview only";
export const DEMO_RESET_LABEL = "Reset demo";
export const DEMO_EXTERNAL_LINK_NOTE = "External links aren't available in the demo.";

const BANNER_ID = "agentmux-demo-banner";
const NOTICE_ID = "agentmux-demo-notice";
/** Height kept free under the app for the bar, so it never covers the status bar or a composer. */
const BANNER_RESERVE = "32px";
const APP_HEIGHT = `calc(100vh - ${BANNER_RESERVE})`;

function baseStyle(el: HTMLElement): void {
    el.style.position = "fixed";
    el.style.left = "50%";
    el.style.transform = "translateX(-50%)";
    el.style.zIndex = "2147483647";
    el.style.boxSizing = "border-box";
    el.style.maxWidth = "calc(100vw - 16px)";
    el.style.pointerEvents = "none";
    el.style.userSelect = "none";
    el.style.whiteSpace = "nowrap";
    el.style.fontFamily = 'system-ui, -apple-system, "Segoe UI", sans-serif';
    el.style.fontSize = "12px";
    el.style.lineHeight = "1.4";
    el.style.fontWeight = "600";
    el.style.letterSpacing = "0.04em";
}

let reset: (() => void) | null = null;

function resetButton(doc: Document): HTMLButtonElement {
    const button = doc.createElement("button");
    button.type = "button";
    button.textContent = DEMO_RESET_LABEL;
    const style = button.style;
    style.marginLeft = "12px";
    style.padding = "0";
    style.border = "0";
    style.background = "none";
    style.color = "inherit";
    style.font = "inherit";
    style.textDecoration = "underline";
    style.cursor = "pointer";
    // The bar lets clicks through to the app under it; its one button takes them.
    style.pointerEvents = "auto";
    button.addEventListener("click", () => reset?.());
    return button;
}

/** Puts a "Reset demo" button in the bar, once the demo holds something of the visitor's to drop. */
export function offerDemoReset(onReset: () => void, doc: Document = document): void {
    reset = onReset;
    const bar = doc.getElementById(BANNER_ID);
    if (bar && !bar.querySelector("button")) bar.appendChild(resetButton(doc));
}

/** Add the fixed, non-dismissable DEMO DATA bar and restore it if it is removed. */
export function installDemoBanner(doc: Document = document): () => void {
    const ensure = (): void => {
        // The app sizes itself from <body>, so a shorter body leaves the bar its own strip.
        if (doc.body && doc.body.style.height !== APP_HEIGHT) {
            doc.body.style.height = APP_HEIGHT;
            doc.documentElement.style.background = "#111318"; // colour: fixed
        }
        if (doc.getElementById(BANNER_ID)) return;
        const bar = doc.createElement("div");
        bar.id = BANNER_ID;
        bar.setAttribute("data-demo-banner", "true");
        bar.setAttribute("role", "note");
        bar.setAttribute("aria-label", DEMO_BANNER_TEXT);
        bar.textContent = DEMO_BANNER_TEXT;
        if (reset) bar.appendChild(resetButton(doc));
        baseStyle(bar);
        bar.style.bottom = "5px";
        bar.style.padding = "2px 14px";
        bar.style.borderRadius = "999px";
        bar.style.background = "#f5b942"; // colour: fixed
        bar.style.color = "#1b1b1b"; // colour: fixed
        bar.style.boxShadow = "0 2px 10px rgba(0, 0, 0, 0.35)";
        // Outside <body>: the app's body is transformed, so a fixed child would sit inside it.
        doc.documentElement.appendChild(bar);
    };
    const remove = (): void => {
        reset = null;
        doc.getElementById(BANNER_ID)?.remove();
        if (doc.body) doc.body.style.height = "";
        doc.documentElement.style.background = "";
    };
    ensure();
    if (typeof MutationObserver === "undefined") return remove;
    const observer = new MutationObserver(ensure);
    observer.observe(doc.documentElement, { childList: true, subtree: true });
    return () => {
        observer.disconnect();
        remove();
    };
}

/** Show a brief host-level note above the banner, outside the app's tree. */
export function showDemoNotice(text: string, doc: Document = document, holdMs = 4000): void {
    let node = doc.getElementById(NOTICE_ID) as HTMLElement | null;
    if (!node) {
        node = doc.createElement("div");
        node.id = NOTICE_ID;
        node.setAttribute("role", "status");
        baseStyle(node);
        node.style.bottom = "52px";
        node.style.padding = "6px 12px";
        node.style.borderRadius = "6px";
        node.style.background = "#20242c"; // colour: fixed
        node.style.color = "#f7f7f7"; // colour: fixed
        node.style.border = "1px solid rgba(255, 255, 255, 0.22)";
        node.style.boxShadow = "0 2px 10px rgba(0, 0, 0, 0.35)";
        (doc.body ?? doc.documentElement).appendChild(node);
    }
    node.textContent = text;
    const anyNode = node as HTMLElement & { __demoNoticeTimer?: ReturnType<typeof setTimeout> };
    if (anyNode.__demoNoticeTimer) clearTimeout(anyNode.__demoNoticeTimer);
    anyNode.__demoNoticeTimer = setTimeout(() => node?.remove(), holdMs);
}
