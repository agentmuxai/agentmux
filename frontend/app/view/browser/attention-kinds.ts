// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// How each kind of browser-pane request looks and answers: one row per kind,
// so a new kind is a row here, not another branch in the banner.

import { PROMPT_CARDS, promptClassOf, type PromptClass } from "@/app/element/ui/prompt-class";
import type { UiTone } from "@/app/element/ui/shared";
import { siteLabel } from "./bypass";

export type AttentionLook = {
    /**
     * The class of the card (spec SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §3): its colour, icon and
     * label come from it, and so does the tone of the main button. Magenta (your turn) is the hand-off's alone.
     */
    promptClass: PromptClass;
    /** The main button's tone where the card means to stand out from its class's (an Allow that unblocks a pane). */
    tone?: UiTone;
    density: "compact" | "comfortable";
    /** The first button: its label and the decision it sends. None: nothing to say yes to. */
    yes?: string;
    answer: "done" | "approve";
    no: string;
    /** A Back button first: the way out of a navigation the pane stopped. */
    back?: boolean;
    /** Show the address the request is about. */
    showUrl?: boolean;
    /** The whole head line, for kinds whose words are all srv's fields. */
    text?: string;
};

/** The class of a browser card by its id in the table of cards (`PROMPT_CARDS`). */
const cls = (id: keyof typeof PROMPT_CARDS): PromptClass => promptClassOf(id);

export function attentionLook(a: BrowserAttention): AttentionLook {
    switch (a.kind) {
        // The person must do something an agent cannot (spec §4): one Done, and a Cancel.
        case "handoff":
            return { promptClass: cls("browser.handoff"), density: "comfortable", yes: "Done", answer: "done", no: "Cancel" };
        // A page asking to leave the pane's sites: Block is the safe answer there.
        case "navigation":
            return {
                promptClass: cls("browser.navigation"),
                density: "compact",
                yes: "Allow",
                answer: "approve",
                no: "Block",
                showUrl: true,
            };
        // Why a navigation didn't load; nothing waits on it
        // (REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md §6.2).
        case "notice":
            // The host's own line about something the person just did in this pane (a link that
            // could not be copied): its words, nothing to go back from.
            if (a.local && a.message) {
                return { promptClass: cls("browser.notice"), density: "compact", answer: "approve", no: "Dismiss", text: a.message };
            }
            // A frame from a site off the pane's list: Allow lets the agent act in it, nothing was stopped.
            if (a.frame) {
                return { promptClass: cls("browser.notice.frame"), tone: "accent", density: "compact", yes: "Allow", answer: "approve", no: "Dismiss", text: frameNoticeText(a) };
            }
            // A file chooser the pane cancelled: the person's own click is what unblocks it.
            if (a.chooser) {
                return { promptClass: cls("browser.notice.chooser"), density: "compact", answer: "approve", no: "Dismiss", text: chooserNoticeText(a) };
            }
            // A navigation the pane stopped: it offers the way out (Back) or Allow, so it is blocked, not news.
            return {
                promptClass: cls("browser.notice.blocked"),
                // Allow is what unblocks the pane: it keeps the accent over Back and Dismiss.
                tone: "accent",
                density: "compact",
                yes: a.allow ? "Allow" : undefined,
                answer: "approve",
                no: "Dismiss",
                back: true,
                showUrl: true,
                text: noticeText(a),
            };
        case "bypass":
            return { promptClass: cls("browser.bypass"), density: "comfortable", yes: "Allow auto-approve", answer: "approve", no: "No" };
        // A terminal line the agent typed, for the person to run or not
        // (SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §4.4).
        case "line":
            return { promptClass: cls("browser.line"), density: "comfortable", yes: "Run it", answer: "approve", no: "Don't run" };
        // Another agent asks to drive the pane (SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §2.3): Not now is the safe answer.
        case "take":
            return { promptClass: cls("browser.take"), density: "comfortable", yes: "Allow", answer: "approve", no: "Not now" };
        // The page's own question (SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md §4.4):
        // the browser's own words for it.
        // (A page's "Leave site?" is never asked: the host answers it Leave.)
        case "dialog":
            return { promptClass: cls("browser.dialog"), density: "comfortable", yes: "OK", answer: "approve", no: "Cancel" };
        // A committing click the agent made (it submits, sends or deletes): it acts as the person, so it is a Confirm.
        case "approval":
            return { promptClass: cls("browser.approval"), density: "comfortable", yes: "Approve", answer: "approve", no: "Cancel" };
        // A kind this table doesn't know yet still asks, so it is shown as the plainer ask rather than as news.
        default:
            if (import.meta.env?.DEV) console.warn(`[attention-kinds] no look for the browser request kind "${String(a.kind)}"`);
            return { promptClass: "allow", density: "comfortable", yes: "Approve", answer: "approve", no: "Cancel" };
    }
}

/** A notice's line: where the pane is limited to, where the page tried to go, and why it stopped. */
export function noticeText(a: BrowserAttention): string {
    const sites = (a.sites ?? []).map(siteLabel).join(", ");
    const where = a.origin ? siteLabel(a.origin) : a.url || "another address";
    const limited = sites ? `this pane is limited to ${sites}` : "this pane is limited to some sites";
    const tried = a.popup ? "open a window at" : "go to";
    const why = a.why ? ` ${a.why}` : "";
    return `Stopped: ${limited}, and the page tried to ${tried} ${where}.${why}`;
}

/** A notice about a frame on the page from a site the pane isn't limited to: the agent can read it, not act in it, until the person allows the site. */
export function frameNoticeText(a: BrowserAttention): string {
    const where = a.origin ? siteLabel(a.origin) : a.url || "another site";
    return `A frame on this page is from ${where}, which this pane isn't limited to, so the agent can read it but can't act in it. Allow adds the site; nothing reloads.`;
}

/** A notice about a file chooser the pane cancelled: the page asked, an agent drives the pane, and the person is told how to answer it themselves. */
export function chooserNoticeText(a: BrowserAttention): string {
    const ask = a.chooser === "choose a folder" ? "choose a folder" : a.chooser === "choose several files" ? "choose files" : "choose a file";
    return `The page asked to ${ask}, but an agent drives this pane, so AgentMux cancelled it. Use Take over, then click again to ${ask} yourself.`;
}

/** A page's dialog text, as shown: the page's words, never more than this. */
export const DIALOG_MESSAGE_MAX = 300;

export function dialogMessage(message: string | undefined): string {
    const m = (message ?? "").trim();
    return m.length > DIALOG_MESSAGE_MAX ? `${m.slice(0, DIALOG_MESSAGE_MAX)}…` : m;
}

/** Whether an approval is a payment in Stripe's test mode, so its card says so (the host sets `test_payment`; only "stripe" counts). */
export function isTestPayment(a: BrowserAttention): boolean {
    return a.kind === "approval" && a.test_payment === "stripe";
}
