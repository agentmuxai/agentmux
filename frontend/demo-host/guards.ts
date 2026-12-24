// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The demo host keeps every "away from the page" action local and records anything the browser
// blocks (a CSP violation or a resource that failed to load) as an error the CI tour fails on.

import { DEMO_EXTERNAL_LINK_NOTE, showDemoNotice } from "./banner";
import type { DemoLog } from "./transport/log";

/** Whether an anchor's href points away from this page's origin or protocol. */
export function isExternalHref(href: string, base: string): boolean {
    const value = href.trim();
    if (!value || value.startsWith("#")) return false;
    // AgentMux's own links (an agent, a task) stay in the app, which opens them itself.
    if (/^agentmux:/i.test(value)) return false;
    try {
        const url = new URL(value, base);
        return url.origin !== new URL(base).origin;
    } catch {
        return true;
    }
}

/** Listen for blocked/failed resources and keep external links inside the demo. Returns its cleanup. */
export function installDemoGuards(log: DemoLog, win: Window = window, doc: Document = document): () => void {
    const onCsp = (event: Event): void => {
        const violation = event as SecurityPolicyViolationEvent;
        const directive = violation.effectiveDirective || violation.violatedDirective || "policy";
        const blocked = violation.blockedURI || "resource";
        log.noteError(`blocked request: ${directive} ${blocked}`);
    };
    const onResourceError = (event: Event): void => {
        const target = event.target;
        if (!(target instanceof Element)) return;
        const tag = target.tagName.toLowerCase();
        const url = (target as HTMLAnchorElement).href || (target as HTMLImageElement).src || "";
        log.noteError(`resource failed to load: ${tag}${url ? ` ${url}` : ""}`);
    };
    const onClick = (event: MouseEvent): void => {
        const target = event.target;
        if (!(target instanceof Element)) return;
        const anchor = target.closest("a[href]");
        if (!anchor) return;
        if (isExternalHref(anchor.getAttribute("href") ?? "", win.location.href)) {
            event.preventDefault();
            showDemoNotice(DEMO_EXTERNAL_LINK_NOTE, doc);
        }
    };
    const originalOpen = win.open;
    const blockedOpen = ((...args: unknown[]): null => {
        void args;
        showDemoNotice(DEMO_EXTERNAL_LINK_NOTE, doc);
        return null;
    }) as typeof win.open;

    doc.addEventListener("securitypolicyviolation", onCsp);
    win.addEventListener("error", onResourceError, true);
    doc.addEventListener("click", onClick, true);
    win.open = blockedOpen;
    return () => {
        doc.removeEventListener("securitypolicyviolation", onCsp);
        win.removeEventListener("error", onResourceError, true);
        doc.removeEventListener("click", onClick, true);
        if (win.open === blockedOpen) win.open = originalOpen;
    };
}
