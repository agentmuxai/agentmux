// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentCard — a definition tile in the agent picker.
 *
 * Per SPEC_AGENT_DEFINITIONS_MODAL_2026_04_23 the card is driven
 * by the CLI catalog when one exists for the provider — the title is
 * the CLI brand name ("Claude Code") and the capability blurb
 * ("Anthropic's coding agent") sits as a caption below. Providers
 * without a catalog entry fall back to the AgentDefinition row's own
 * description/name fields.
 *
 * Clicking the body opens the template's new-agent panel under its
 * row (starting with the install if the CLI isn't installed yet).
 * When `installed === false`, a
 * bottom-right "Click to install" ribbon is overlaid on the card —
 * like a "For Sale" sign. The ribbon disappears once installation
 * succeeds (the picker re-runs install.check when the panel's install
 * ends); while it runs the ribbon reads "Installing…".
 */

import { Button, TagList, type TagSpec } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { focusManager } from "@/app/store/focusManager";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { ProviderLogo } from "@/element/ProviderLogo";
import { createMemo, createSignal, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";
import { cardCaption, getCliCatalogEntry } from "../defaults/cli-catalog";
import { accessTagsFor } from "../defaults/provider-access-model";
import type { PinDrift } from "../providers/version-drift";
import { AccessTagDetail } from "./AccessTagDetail";

interface AgentCardProps {
    agent: AgentDefinition;
    launching: boolean;
    disabled: boolean;
    /** undefined = not yet checked.
     *  true = the CLI was found (AgentMux's install, or the user's own copy of
     *  a CLI AgentMux doesn't install).
     *  false = not found — render the bottom-right ribbon. */
    installed: boolean | undefined;
    /** Its CLI is being installed (the run outlives its panel): the ribbon says so. */
    installing?: boolean;
    /** Its new-agent panel is open below its row. */
    expanded?: boolean;
    /** Why this agent cannot start, in one sentence: its harness is no longer offered. The card says it in place of its caption,
     *  carries an "Unavailable" tag, and the picker passes `disabled` with it. The agent and its history stay. */
    unavailable?: string;
    /**
     * How the installed CLI relates to the version AgentMux pins. Only
     * `"behind-pin"` renders anything; every other state (including
     * `"unknown"`, which is what a provider with no pin or no readable version
     * resolves to) is deliberately silent. A card is a launch affordance, not
     * a version dashboard — the Toolchain pane is where the full picture
     * lives. See `../providers/version-drift.ts`.
     */
    drift?: PinDrift;
    /**
     * Opens or closes this template's new-agent panel.
     * The synthetic `MouseEvent` is forwarded so the parent can read
     * modifier keys (Shift/Ctrl/Alt).
     */
    onLaunch: (agent: AgentDefinition, evt?: MouseEvent | KeyboardEvent) => void;
    /**
     * Option E (PR 2 of 2): when true, this card's agent has a
     * non-empty session zone (`agent:<defId>:current`). Renders a small
     * "+ New" secondary button for a fresh start. The picker passes
     * `false` for every template today.
     */
    hasCurrentSession?: boolean;
    /** Option E: invoked when the user clicks the "+ New" affordance.
     *  Parent archives the current zone and starts a fresh session. */
    onNewSession?: (agent: AgentDefinition) => void;
    /**
     * Phase 2 (Q2 Decision Y — hide templates): right-click handler.
     * Currently only the templates tier wires this up so the user can
     * hide a template. My-agent rows leave it undefined and the card
     * falls back to the browser default context menu.
     */
    onContextMenu?: (agent: AgentDefinition, evt: MouseEvent) => void;
    /** When true this card is the picker's default choice (the
     *  most-recently-used agent) — focus it on mount so Enter launches
     *  it and the focus ring marks it as the default. */
    defaultFocus?: boolean;
    /** The pane this card renders in. Scopes `defaultFocus` to "only if this
     *  is the selected pane and the user isn't already typing in it". */
    blockId?: string;
    /** Said after the title, to tell two cards of one harness apart: "(Omarchy)" or "(AgentMux)" on Omarchy. */
    titleSuffix?: string;
    /** Chips shown before the card's own (the Omarchy group's default star and sign-in state). */
    extraTags?: TagSpec[];
    /** Muse Code is installed, but its Windows sandbox setup hasn't run yet. */
    setupNeeded?: boolean;
}

/** Below this width a card shows two chips and its corner action drops to its own line. */
const NARROW_CARD_PX = 300;

/**
 * Below this content width the install words do not fit.
 * At 200% a 168px pane measures about 35px of card content and the word runs
 * past the edge. A 200px pane measures about 51px and the words fit. The icon
 * replaces the words only under 44px. Wider cards still wrap them.
 */
const RIBBON_ICON_PX = 44;

/** What a card's parts share: its props, the tags it shows, whether it is narrow, and its element. */
interface CardState {
    props: AgentCardProps;
    title: () => string;
    caption: () => string;
    tags: Accessor<TagSpec[]>;
    chipCount: Accessor<number>;
    hasAction: () => boolean;
    narrow: Accessor<boolean>;
    /** The install ribbon is the icon alone: the card is too narrow for the words. */
    ribbonIcon: Accessor<boolean>;
    /** The card's element, once it is in the page. */
    el: { current: HTMLDivElement | undefined };
    /** Where the pointer went down, until the click that follows. */
    press: { at: { x: number; y: number } | undefined };
}

function createCardState(props: AgentCardProps): CardState {
    const catalog = createMemo(() => getCliCatalogEntry(props.agent.provider));
    const title = () => {
        const base = catalog()?.displayName || props.agent.name;
        return props.titleSuffix ? `${base} ${props.titleSuffix}` : base;
    };
    const caption = () => props.unavailable || cardCaption(catalog()) || props.agent.description || props.agent.name;
    const tags = createMemo<TagSpec[]>(() => cardTags(props));
    const chipCount = createMemo(() => tags().filter((t) => t.kind !== "ribbon").length);
    // A corner action (the ribbon, or "+ New") the card shows now.
    const hasAction = () => props.installed === false || (!!props.hasCurrentSession && !props.launching);
    const [narrow, setNarrow] = createSignal(false);
    const [ribbonIcon, setRibbonIcon] = createSignal(false);
    const el: CardState["el"] = { current: undefined };
    watchWidth(el, setNarrow, setRibbonIcon);
    claimDefaultFocus(props, el);
    return { props, title, caption, tags, chipCount, hasAction, narrow, ribbonIcon, el, press: { at: undefined } };
}

// The card's tags (docs/specs/SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29.md §3):
// the ribbon is what a click will do; the chips, in the kit's fixed order, are
// properties: Free and Local from the access data, and a newer pinned CLI.
function cardTags(props: AgentCardProps): TagSpec[] {
    const out: TagSpec[] = [...(props.extraTags ?? [])];
    if (props.unavailable) {
        out.push({ id: "unavailable", label: t("agentCard.unavailable"), tone: "warn", group: "fact", title: props.unavailable });
        return out;
    }
    if (props.installed === false) {
        out.push({
            id: "install",
            kind: "ribbon",
            tone: "ok",
            icon: "download",
            label: props.installing ? t("agentCard.installing") : t("agentCard.install"),
        });
    }
    if (props.installed !== false && props.setupNeeded) {
        out.push({
            id: "setup-needed",
            label: t("museSandbox.setupNeeded"),
            tone: "warn",
            icon: "shield-halved",
            group: "fact",
            title: t("museSandbox.setupNeededTip"),
        });
    }
    const now = new Date();
    for (const tag of accessTagsFor(props.agent.provider, now)) {
        out.push({
            id: tag.label.toLowerCase(),
            label: tag.label === "Free" ? t("agentPicker.filters.free") : t("agentPicker.filters.local"),
            tone: tag.tone,
            icon: tag.icon,
            group: tag.label === "Free" ? "plan" : "where",
            detail: <AccessTagDetail tag={tag} />,
        });
    }
    // Not alongside the install ribbon: "not installed" already supersedes "out of
    // date", and two calls to action on one card is what the ribbon's spec says not to do.
    if (props.installed !== false && props.drift === "behind-pin") {
        out.push({
            id: "update",
            label: t("agentCard.update"),
            tone: "warn",
            icon: "circle-up",
            group: "fact",
            title: t("agentCard.updateTitle"),
        });
    }
    return out;
}

/** How many chips a card shows before folding the rest into "+N": three, two when narrow. */
export function chipSlots(narrow: boolean): number {
    return narrow ? 2 : 3;
}

/** The install ribbon is the icon alone when the card's content is under 44px. */
export function installRibbonIsIcon(contentWidth: number): boolean {
    return contentWidth < RIBBON_ICON_PX;
}

// A narrow card shows two chips, the rest folding into "+N", and its corner action
// moves to its own line under them (`agent-card--narrow` in _picker.scss).
function watchWidth(
    el: CardState["el"],
    setNarrow: (narrow: boolean) => void,
    setRibbonIcon: (icon: boolean) => void,
): void {
    onMount(() => {
        const cardEl = el.current;
        if (typeof ResizeObserver === "undefined" || !cardEl) return;
        const observer = new ResizeObserver((entries) => {
            const width = entries[0]?.contentRect.width ?? 0;
            if (width > 0) {
                setNarrow(width < NARROW_CARD_PX);
                setRibbonIcon(installRibbonIsIcon(width));
            }
        });
        observer.observe(cardEl);
        onCleanup(() => observer.disconnect());
    });
}

function claimDefaultFocus(props: AgentCardProps, el: CardState["el"]): void {
    onMount(() => {
        if (!props.defaultFocus || props.disabled || !props.blockId) return;
        // Through the shared guard, never a bare focus(): this used to take
        // the caret from whichever pane the user was typing in, and scroll the
        // picker down to the "New Agent" header — on every `agents:changed`
        // refetch, since those used to remount the card
        // (REPORT_AGENT_PANE_SIDE_BY_SIDE_SCROLL_AND_FOCUS_QUIRKS_2026_09_23.md §2).
        focusManager.claimFocusOnMount(props.blockId, () => {
            el.current?.focus({ preventScroll: true });
            return true;
        });
    });
}

// A press on a chip (to read its tooltip) is the chip's own, not the card's: it must not
// open or close the creation panel. The chip row is stretched to the card, so the empty
// part of that row is the card's, and a press there still opens it.
const onChip = (e: Event) =>
    e.target instanceof Element && e.target.closest(".agent-card-tags .ui-tag") !== null;

/** How far the pointer may move between press and release for it to count as a click, not a drag. */
const DRAG_PX = 4;

function handleCardClick(s: CardState, e: MouseEvent) {
    const { props } = s;
    const at = s.press.at;
    s.press.at = undefined;
    if (onChip(e)) return;
    // A drag that selected the card's words is not a pick, and neither is the second click of a
    // double-click that selected one. A click on words selected earlier is: the browser keeps
    // that selection until after the click, so the selection alone says nothing.
    const dragged = !!at && Math.hypot(e.clientX - at.x, e.clientY - at.y) > DRAG_PX;
    if ((dragged || e.detail > 1) && holdsSelection(s.el.current)) return;
    if (!props.disabled) props.onLaunch(props.agent, e);
}

/** Whether text of `el` is selected. */
function holdsSelection(el: HTMLElement | undefined): boolean {
    const sel = window.getSelection();
    return !!el && !!sel && !sel.isCollapsed && (el.contains(sel.anchorNode) || el.contains(sel.focusNode));
}

function handleKeyDown(s: CardState, e: KeyboardEvent) {
    const { props } = s;
    if (onChip(e)) return;
    if (typeToFilter(s, e)) return;
    if (props.disabled) return;
    if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        props.onLaunch(props.agent, e);
    }
}

// Type to filter: the picker focuses its first card (Enter launches it),
// but a printable key goes into the pane's filter box, so landing on the
// picker after a close still lets the user type right away.
// SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md §2d.
function typeToFilter(s: CardState, e: KeyboardEvent): boolean {
    const cardEl = s.el.current;
    const filter = () => cardEl?.closest("[data-blockid]")?.querySelector<HTMLInputElement>("input[data-pane-focus]");
    // An IME composition starting (CJK and others): move the caret to the
    // filter and let the composition happen there.
    if (e.isComposing || e.key === "Process" || e.keyCode === 229) {
        const input = filter();
        input?.focus({ preventScroll: true });
        return input != null;
    }
    if (e.key.length !== 1 || e.key === " " || e.ctrlKey || e.metaKey || e.altKey) return false;
    const input = filter();
    if (!input) return false;
    e.preventDefault();
    input.focus({ preventScroll: true });
    const end = input.value.length;
    input.setRangeText(e.key, end, end, "end");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    return true;
}

function handleNewClick(s: CardState, e: MouseEvent) {
    const { props } = s;
    // Don't bubble up — outer card click would auto-continue and
    // race the archive RPC we're about to fire.
    e.stopPropagation();
    if (props.disabled) return;
    props.onNewSession?.(props.agent);
}

function handleContextMenu(s: CardState, e: MouseEvent) {
    const { props } = s;
    // Only intercept if a handler is wired. Otherwise let the
    // browser show its default menu (useful for "Inspect" in
    // dev). The handler is responsible for preventDefault.
    if (props.onContextMenu) {
        props.onContextMenu(props.agent, e);
    }
}

export const AgentCard = (props: AgentCardProps): JSX.Element => {
    const s = createCardState(props);
    const { title, caption, chipCount, hasAction, narrow, ribbonIcon, tags } = s;
    return (
        <div
            ref={(el) => (s.el.current = el)}
            class={`agent-card${props.launching ? " agent-card--launching" : ""}`}
            classList={{
                "agent-card--disabled": props.disabled,
                "agent-card--needs-install": props.installed === false,
                "agent-card--open": !!props.expanded,
                "agent-card--has-tags": chipCount() > 0,
                "agent-card--has-action": hasAction(),
                "agent-card--narrow": narrow(),
                "agent-card--ribbon-icon": ribbonIcon(),
            }}
            onMouseDown={(e) => (s.press.at = { x: e.clientX, y: e.clientY })}
            onClick={(e) => handleCardClick(s, e)}
            onContextMenu={(e) => handleContextMenu(s, e)}
            onKeyDown={(e) => handleKeyDown(s, e)}
            // Typed letters go on to the pane's filter box (typeToFilter); early-boot.js reads this too.
            data-types-to-filter=""
            role="button"
            tabIndex={props.disabled ? -1 : 0}
            aria-disabled={props.disabled}
            aria-expanded={props.expanded === undefined ? undefined : props.expanded}
            aria-label={t("agentCard.launch", { name: title() })}
        >
            {/* Harness icon only — no vendor badge. This section is
                explicitly about picking a harness (see the section hint
                text in AgentPicker.tsx: "you'll pick which model it uses
                next"), so the vendor badge DualProviderLogo overlays is
                redundant here. MyAgentsList.tsx (an already-launched
                agent, where the model vendor is a real, relevant fact
                about that specific instance) still uses DualProviderLogo
                with its badge, unchanged. */}
            <ProviderLogo provider={props.agent.provider} size={28} class="agent-card-icon" />
            <span class="agent-card-info">
                <span class="agent-card-title">{title()}</span>
                <span class="agent-card-caption">{caption()}</span>
            </span>
            {/* No runtime badge here. A template is runtime-agnostic —
                the host/container choice is made when you instantiate it
                (in the panel that opens under the card), not a property of the
                template itself. The badge belongs on a launched session
                (MyAgentsList), where the runtime is concrete. */}
            {/* The ribbon (what a click will do) and the chips (Free, Local, an update
                note), as the kit's Tag. The old install ribbon and upgrade badge were
                hand-rolled copies of it. */}
            <TagList tags={tags()} max={chipSlots(narrow())} ribbonIcon={ribbonIcon()} size="xs" class="agent-card-tags" />
            <NewSessionButton s={s} />
            <Show when={props.launching}>
                <span class="agent-card-spinner" />
            </Show>
        </div>
    );
};

AgentCard.displayName = "AgentCard";

/** Option E (PR #1008): "+ New" affordance — visible only
 *  when the agent has an in-progress session. This
 *  button asks the parent to archive the current zone
 *  and start fresh. Hidden during install ribbon
 *  state to avoid double-CTA overlap. */
function NewSessionButton(p: { s: CardState }) {
    const { s } = p;
    const { props, title } = s;
    return (
        <Show when={props.hasCurrentSession && props.installed !== false && !props.launching}>
            <Button
                density="compact"
                class="agent-card-new-session-btn"
                onClick={(e) => handleNewClick(s, e)}
                title={t("agentCard.newSessionTitle")}
                aria-label={t("agentCard.newSessionLabel", { name: title() })}
                tabIndex={props.disabled ? -1 : 0}
            >
                {t("agentCard.newSession")}
            </Button>
        </Show>
    );
}
