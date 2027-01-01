// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The class of a card or prompt, written once: what kind of thing it is (blocked, confirm, allow,
 * your turn, question, notice) decides its colour, icon and label, so a person sees at a glance
 * whether they must DO something, DECIDE something or just KNOW something. The frame that paints
 * it is `PromptFrame` (prompt-frame.tsx, prompt-frame.scss); the contrast test
 * (prompt-class-contrast.test.ts) measures with the tokens here, so what is measured is what is painted.
 * docs/specs/SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §2, §3 and §5.
 */

import type { UiTone } from "./shared";

export type PromptClass = "blocked" | "confirm" | "allow" | "your-turn" | "question" | "notice";

/** The classes, most demanding first: when two fit, the one earlier here wins (spec §2, "Mixed cases"). */
export const PROMPT_CLASSES: readonly PromptClass[] = ["your-turn", "confirm", "blocked", "allow", "question", "notice"];

type PromptClassLook = {
    /** The dictionary key of the label under the icon ("Your turn"). */
    labelKey: string;
    /** The icon, a Font Awesome class: the class is told by it as well as by the colour. */
    icon: string;
    /** The theme token of the class colour (the left bar and the icon read it). */
    colour: string;
    /** Its `-edge` token, where the theme has one (a theme whose colour is short as an outline overrides only this). */
    edge: string;
    /** The kit's button tone for the card's main button. */
    tone: UiTone;
};

export const PROMPT_CLASS_LOOK: Record<PromptClass, PromptClassLook> = {
    blocked: { labelKey: "prompt.class.blocked", icon: "fa-triangle-exclamation", colour: "warning-color", edge: "warning-edge", tone: "neutral" },
    confirm: { labelKey: "prompt.class.confirm", icon: "fa-shield-halved", colour: "error-color", edge: "error-edge", tone: "danger" },
    allow: { labelKey: "prompt.class.allow", icon: "fa-lock-open", colour: "accent-color", edge: "accent-edge", tone: "accent" },
    // Magenta is for this class and nothing else: a card in it waits for the person's hands, not their permission.
    "your-turn": { labelKey: "prompt.class.yourTurn", icon: "fa-hand", colour: "attention-color", edge: "attention-color", tone: "attention" },
    question: { labelKey: "prompt.class.question", icon: "fa-circle-question", colour: "secondary-text-color", edge: "secondary-text-color", tone: "neutral" },
    notice: { labelKey: "prompt.class.notice", icon: "fa-circle-check", colour: "success-color", edge: "success-edge", tone: "neutral" },
};

/** The header's tint is the class colour at this share over the panel surface (what prompt-frame.scss paints). */
export const PROMPT_FILL_PCT = 8;

/** The header's icon is the class colour at this share over the main text colour: the hue stays, and it reads on the tint in every theme. */
export const PROMPT_ICON_PCT = 70;

/**
 * Every card in the inventory (spec §3) and its class: the one table, not a choice per card. A card
 * names its id here; one that is not listed is a Notice and warns in development (`promptClassOf`).
 */
export const PROMPT_CARDS = {
    "browser.handoff": "your-turn",
    "browser.take": "allow",
    "browser.notice": "notice",
    "browser.notice.frame": "notice",
    "browser.notice.blocked": "blocked",
    "browser.notice.chooser": "blocked",
    "browser.bypass": "confirm",
    "browser.line": "confirm",
    "browser.dialog": "allow",
    // A click that submits, sends or deletes (an agent acting as the person): the spec leaves this path to the builder.
    "browser.approval": "confirm",
    "browser.credential-use": "allow",
    "browser.signin-offer": "allow",
    "browser.auth-modal": "your-turn",
    "vault.use": "allow",
    "vault.request": "your-turn",
    "vault.proposal": "allow",
    "agent.start": "allow",
    "agent.notice": "blocked",
    // The model server changed (an Undo for a while): it happened, and the person is told.
    "agent.endpoint-notice": "notice",
    "agent.shutdown": "confirm",
    // An agent that a message AgentMux could not prove reached, paused until the person answers (its dangerous calls wait).
    "agent.turn-gate": "confirm",
    "app.upgrade": "confirm",
    "desktop.request": "confirm",
    "widget.install": "allow",
    "widget.install.key-changed": "confirm",
    "pane.folder-overlap": "allow",
    "pane.pin": "allow",
    "pane.pin.key-changed": "confirm",
    "pane.service": "allow",
    "pane.service.key-changed": "confirm",
    "jekt.needs-you": "confirm",
    // A sensitive message waits for the agent's leader first: the person is told, and asked nothing.
    "jekt.waiting-leader": "notice",
    "ssh.approval": "allow",
    "ssh.approval.secret": "your-turn",
    "agent.question": "question",
    "agent.decision": "allow",
    "agent.decision.high-risk": "confirm",
    "confirm.destructive": "confirm",
    "confirm.window": "confirm",
    "pane.media-permission": "allow",
    "notice.status": "notice",
} as const satisfies Record<string, PromptClass>;

type PromptCardId = keyof typeof PROMPT_CARDS;

/** The class of a card by its id. An id the table lacks is a Notice, and says so in development, so a new card cannot ship unclassed. */
export function promptClassOf(id: string): PromptClass {
    const known = (PROMPT_CARDS as Record<string, PromptClass | undefined>)[id];
    if (known) return known;
    if (import.meta.env?.DEV) console.warn(`[prompt-class] "${id}" has no class in PROMPT_CARDS; showing it as a Notice`);
    return "notice";
}

/** What a card's author answers to tell Confirm from Allow (spec §5). */
type AskFacts = {
    /** It cannot be undone. */
    irreversible?: boolean;
    /** It sends something out of the machine, or acts as the person. */
    outward?: boolean;
    /** It changes a sign-in method, a key, billing or a security setting. */
    changesSecurity?: boolean;
    /** It widens what an agent may do without asking (a power, auto-approve, desktop control). */
    widensPower?: boolean;
    /** It runs a command. */
    runsCommand?: boolean;
};

/** Confirm if any fact is true, otherwise Allow: the test written once, applied by the card's author. */
export function classifyAsk(facts: AskFacts): "confirm" | "allow" {
    return facts.irreversible || facts.outward || facts.changesSecurity || facts.widensPower || facts.runsCommand ? "confirm" : "allow";
}

/** The kit's button tone for a class's main button (Confirm is red, Allow blue, Your turn magenta). */
export function promptTone(cls: PromptClass): UiTone {
    return PROMPT_CLASS_LOOK[cls].tone;
}
