// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentComposerStrip — the status lines that sit directly above the textarea in the agent pane composer region:
 * the model button, the seat tag, the account, the context reading, the CPU and memory readout, and Shell with the
 * NATIVE / CONTAINER tag, the jump arrow and the eye. Which item goes on which line, from their measured widths,
 * is composer-lines.ts; putting them there is composer-lines-view.tsx; which of them take their short form is
 * composer-forms.ts.
 *
 * The strip bar itself is not clickable. "Shell" is the sole toggle for
 * the details drawer (the AgentShellSubblock terminal — "system"-tagged
 * activity-log lines write directly into it rather than a separate panel,
 * see useShellLogBridge.ts's `log`/`handleShellTermReady`).
 * Mode/Model/Effort used to be
 * three separate FlyoutMenu drop-up pills here (SPEC_COMPOSER_STRIP_MODE_TOPLEVEL_2026_07_02
 * Fix 7); they're now consolidated into one AgentRuntimeDropup trigger + panel
 * — see docs/specs/SPEC_AGENT_RUNTIME_DROPUP_2026_07_09.md.
 */

import type { AutoCompactPoint } from "@/app/store/agent-pane-state/auto-compact";
import type { CompactionState } from "@/app/store/agent-pane-state/types";
import { getSettingsKeyAtom } from "@/app/store/global";
import type { ContextCompactedNode } from "../../../agent-model/types";
import { compactionOnlyTitle, readAgentCompactAt, selfCompactAt, type CompactionHistory } from "./compaction-hover";
import { formatCompactNumber } from "@/util/format-count";
import clsx from "clsx";
import { Show, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack, type Accessor, type JSX } from "solid-js";
import { Button } from "@/app/element/ui/Button";
import { AgentSessionStats } from "./AgentSessionStats";
import type { SessionStats } from "../../../agent-model/types";
import { AgentRuntimeDropup } from "./AgentRuntimeDropup";
import { harnessOffersChoice } from "../harness-options";
import { RuntimeBadge } from "./RuntimeBadge";
import { shortenEmail } from "@/app/view/identity/identity-model";
import { compactionCountdownText, contextTitle, ctxBand } from "./context-bandwidth";
import { lineCost, type StripLine } from "./composer-lines";
import { StripLines, createShownLines, createSlotNodes, parkSlot } from "./composer-lines-view";
import { useBlockStats } from "@/app/hook/useBlockStats";
import { BlockStatsBadge } from "@/element/blockstats";
import { FIGURE_CH, figureBox, formatTokenFigure, onlyFiguresChanged } from "@/util/figures";
import { ACCOUNT_BUDGETS, LABEL_KEY, SEAT_KEY, accountInitial, foldLabelWidth, shortContextText } from "./composer-forms";
import type { JumpPhase } from "../hooks/walk-back";
import { noteStripArranged, registerJumpArrow } from "../jump-place";
import { MessageJumpButtons } from "./MessageJumpButtons";
import { useSlotForms } from "./composer-forms-probes";
import { useHeldAccount } from "./composer-first-draw";
import { isContainerAgentMode, runtimeKindOfAgentMode } from "@/util/runtime-kind";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { readSeatMeta, seatTooltipLine } from "@/app/agent-model/seat-format";
import { SeatTag } from "@/app/agent-model/seat-tag";
import { accountKindLabel } from "../failure/google-account-kind";
import { fitChipLabel, unknownAccount } from "./account-unknown";
import { type RunIdentity, runIdentityHow } from "./run-identity";

// ── Props ──────────────────────────────────────────────────────────────────

interface AgentComposerStripProps {
    /** True while a turn is in flight. */
    loading?: boolean;
    /** Reducer-projected: activity log panel open/closed. */
    logOpen: boolean;
    /** Dispatches `DetailsToggle` to the pane reducer. */
    onToggleLog: () => void;
    /** Tokens in context: the main agent's latest call's whole prompt — a
     *  reading that already passed `plausibleReading` (context-reading.ts). */
    contextTokens?: number | null;
    /** How many images the conversation holds, for the Runtime panel's model list. */
    conversationImages?: () => number;
    /** The model's context window. undefined = unknown (the strip then shows
     *  the token count alone, with no fill band). */
    contextWindow?: number;
    /** Where the two numbers come from (`contextReadingNote`), appended to
     *  the reading's tooltip and shown in its popover. */
    contextNote?: string;
    /** Where auto-compaction happens (auto-compact.ts): the CLI's own point,
     *  "off", or — when absent — the default window − 33K, assumed. */
    autoCompact?: AutoCompactPoint | null;
    /** The latest compaction in the conversation, for the reading's hover; null: none yet. Left out, the hover says nothing about compactions. */
    lastCompaction?: ContextCompactedNode | null;
    /** Resolved model id on the last main-agent reply (the Runtime menu shows it). */
    lastReplyModel?: string | null;
    /** Durable logged-in/out state (useAgentControllerStatus's authStatus) —
     *  rendered as a small red/green tag right of the context text. Hidden
     *  entirely for "unknown" (before the first auth check resolves), so the
     *  strip doesn't flash a wrong color for an instant on every mount. */
    authStatus?: "authenticated" | "unauthenticated" | "unknown";
    /** Login email of the account this agent is bound to, when the provider
     *  recorded one (the account's `context.email`). Replaces "Logged in" with the
     *  address, shortened to 22 characters (`shortenEmail`); the tooltip keeps
     *  it whole. Ignored unless `authStatus` is "authenticated" (or see `signInCheckedLater`). */
    authEmail?: string;
    /** What the run signed in with when that is not the linked account (a Google Cloud key or sign-in, an API key): its
     *  address is shown in place of `authEmail`, and none of the linked account's. */
    runIdentity?: RunIdentity;
    /** A container agent: its sign-in is checked when a turn starts, so `authStatus` stays "unknown"
     *  and the chip still shows the account (when known and switchable). */
    signInCheckedLater?: boolean;
    /** Whether this agent has another account to switch to (same provider,
     *  signed in — `computeAccountBindCandidates`). While signed in, idle, and
     *  true, the chip is a link that calls `onSwitchAccount`; otherwise it stays
     *  plain text. SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26.md. */
    canSwitchAccount?: boolean;
    /** Opens the account picker at the click. A switch restarts the agent, so
     *  the chip only offers it when no turn is running (`loading`) and no
     *  compaction is in progress (`compacting`). */
    onSwitchAccount?: (e: MouseEvent) => void;
    /** The account a queued switch moves to when the turn ends. */
    pendingAccountLabel?: string;
    /** While the agent has its window to reach a safe point before the switch: the countdown line. */
    prepCountdown?: string;
    /** "Switch now": the chip's click while that window is open. */
    onSwitchNow?: () => void;

    /** Cumulative cost/tokens/duration for this pane, shown in the
     *  session-stats popover the context reading opens. */
    sessionTotals?: SessionStats | null;

    // ── Inline model / effort controls ────────────────────────────
    /** Block id — needed for applyRuntimeChange. */
    blockId?: string;
    /** Block atom — reads current model/effort from meta. */
    blockAtom?: () => Block | undefined;
    /** Provider id — needed for applyRuntimeChange. */
    providerId?: string;
    /** `block.meta["agentMode"]` — "host" or "container". Drives the compact
     *  NATIVE/CONTAINER tag next to the model selector (replaces the old,
     *  confirmed-inert "Host — full system access" / "Container — isolated
     *  Docker sandbox" pane row — see
     *  docs/specs/SPEC_AGENT_PANE_SCROLL_FOLLOW_AND_STATUS_OVERLAY_2026_07_24.md §3.2). */
    agentMode?: string;
    /**
     * Live "compaction in progress" state (reducer-owned, set by the
     * `PreCompact` hook's `compaction_started` signal). Gates the manual
     * Compact button (`canCompact()` below) and its tooltip. The
     * "Compacting…" + live elapsed readout this used to also drive here
     * moved to `AgentWorkingRow` (2026-08-27, Part 2 of
     * SPEC_REMOVE_AGENT_UNRESPONSIVE_DETECTION_2026_08_25.md) — see
     * `agent-view.tsx`'s `<AgentWorkingRow compacting=.../>` call site.
     */
    compacting?: CompactionState | null;
    /**
     * Manually trigger compaction now, instead of waiting for the CLI's
     * own auto-compact threshold. Claude and Codex (srv compacts a Codex
     * thread on "/compact", subprocess/codex_compact.rs). Sends the
     * literal text "/compact" through the normal send-message path
     * (agent-view.tsx's handleSendMessage), which the CLI's persistent
     * stream-json stdin protocol recognizes as its real /compact command
     * (verified empirically against a live `claude` process — see
     * docs/reports/REPORT_TOKEN_ACCOUNTING_AND_COMPACTION_CONTROL_2026_08_18.md
     * §6). Deliberately NOT routed through the SlashCommand registry
     * (commands/providers/claude.ts) — a REGISTERED command's handler
     * returning `{kind:"passthrough"}` is a documented no-op in
     * dispatch.ts's `formatResult` ("passthrough from a handler is a
     * noop here... ignored"), so registering `/compact` there would
     * actually swallow it instead of forwarding it. Leaving it
     * unregistered means dispatchSlashCommand's own top-level
     * unknown-command path returns passthrough BEFORE calling any
     * handler, which useAgentCommands.sendMessage correctly forwards
     * as a real turn — the same path a user manually typing "/compact"
     * already takes today.
     */
    onCompact?: () => void;
    /** Compacts the conversation, then moves the agent to the model on the route: the model panel's rows for a model too small for it. */
    onCompactThenSwitch?: (route: string, model: string) => Promise<void>;
    onMovedToRoute?: () => void;
    /** The pane's view when it is not the plain Full one ("Standard", "Replies · this pane"), which the eye names and is tinted for; none while the pane shows everything. */
    viewChip?: string | null;
    /** The View popover is open, for the eye's expanded state. */
    viewOpen?: boolean;
    onOpenView?: () => void;
    /** Shown while the loaded document has a message of the person's. */
    showJumpPrevious?: Accessor<boolean>;
    /** The marked message is the oldest, so the arrow stays and says there is no earlier one. */
    jumpAtOldest?: Accessor<boolean>;
    /** What the last Up is waiting for or stopped at. */
    jumpPhase?: Accessor<JumpPhase>;
    /** Jump to the person message before the one marked: the same action as Alt+Up. */
    onJumpPrevious?: () => void;
    /** The person stands on an older message, so Next is there too. */
    showJumpNext?: Accessor<boolean>;
    /** Go to the message after the one marked: the same action as Alt+Down. */
    onJumpNext?: () => void;
}

/** `compact`: the slot has a compact form, which `render` draws while its first argument says so (composer-forms.ts). */
type Slot = {
    key: string;
    compact?: boolean;
    /** Character budgets between the full and compact forms, widest first (composer-forms.ts `ACCOUNT_BUDGETS`). */
    budgets?: readonly number[];
    render: (compact: Accessor<boolean>, budget?: Accessor<number | undefined>, forProbe?: boolean) => JSX.Element;
};

/** The pieces of the props the slots and the layout both read. */
interface StripDerived {
    showControls: () => boolean;
    ctxClass: () => string;
    hasSessionToManage: () => boolean;
    ctxText: () => string | null;
    ctxCountdownText: () => string | null;
    offersCompact: () => boolean;
    canCompact: () => boolean;
}

/** The elements the measurement reads; assigned during render (`let`s before the split). */
interface StripRefs {
    stripRef: HTMLDivElement | undefined;
    rowsRef: HTMLDivElement | undefined;
    // Rev 6 — real measured widths per slot, keyed by slot.key. Populated
    // by the measuring effect from each slot's `display: contents` ref
    // wrapper (see the render output); a plain mutable object, not a
    // signal, since it's only ever read inside that same effect right
    // after the DOM it describes has committed — no other reactive
    // consumer needs it directly.
    measureRefs: Record<string, HTMLElement | undefined>;
}

/** The size from which the hover says the agent picks its own moment to compact, by the live settings; null when it is not offered the choice. */
function selfCompactSize(providerId: string | undefined): number | null {
    return selfCompactAt(providerId, getSettingsKeyAtom("agent:compacthints")() ?? true, getSettingsKeyAtom("agent:compacthintat")() ?? 400000);
}

/** What the reading's hover says about compactions; undefined when the strip is not given the history. */
function compactionHistoryOf(props: AgentComposerStripProps): CompactionHistory | undefined {
    return props.lastCompaction === undefined
        ? undefined
        : { last: props.lastCompaction, running: props.compacting, agentSentAt: readAgentCompactAt(props.blockAtom?.()?.meta) };
}

function createStripDerived(props: AgentComposerStripProps): StripDerived {
    // Mode · Model · Effort for Claude and Codex (Codex's own models, levels and sandbox
    // modes, runtime-capabilities.ts). Others have their own model lists — spec §1.3.
    // An ACP harness gets Model · Effort once it has reported its models (`harness-options.ts`).
    const showControls = () =>
        props.blockAtom != null &&
        (props.providerId === "claude" || props.providerId === "codex" || harnessOffersChoice(props.providerId, props.blockAtom()?.meta));

    // Context text color based on proximity to compaction threshold.
    const ctxClass = (): string => {
        const t = props.contextTokens;
        const w = props.contextWindow;
        if (t == null || t <= 0 || w == null) return "";
        const b = ctxBand(t, w, props.autoCompact);
        return `agent-composer-strip-ctx--${b}`;
    };

    // Archive/Export live behind the ctx reading's popover, but the reading
    // itself only exists once a turn has reported context usage. A pane with
    // history and no reading yet — exactly the state the interrupted /
    // resume-failed banners describe — would otherwise have no way to reach
    // session management at all, which `AgentControlBar` always offered
    // (ReAgent P1 on #3436). In that case the slot still renders, labelled
    // "session" instead of a token count.
    const hasSessionToManage = (): boolean => {
        if (props.providerId !== "claude") return false;
        const meta = props.blockAtom?.()?.meta;
        if (!meta) return false;
        const lines = (meta["session:line_count"] as number | undefined) ?? 0;
        const archivedAt = (meta["session:archived_at"] as number | undefined) ?? 0;
        return lines > 0 || archivedAt > 0;
    };

    const ctxText = (): string | null => {
        const t = props.contextTokens;
        const w = props.contextWindow;
        if (t == null || t <= 0) return null;
        if (w == null) return `${formatTokenFigure(t)} ctx`;
        return `${formatTokenFigure(t)} / ${formatCompactNumber(w)}`;
    };

    // Tier 3 — explicit countdown, visible inline (not hover-gated) once
    // the fill level is worth calling out. null below the mid band, or
    // whenever the window itself is unknown (nothing to count down from).
    //
    // Gated to Claude only (Codex P2 on PR #2729): `compactionThreshold()`
    // hard-codes Claude Code's own ~33K auto-compact buffer
    // (context-window.ts's own doc comment). A non-Claude provider that
    // happens to report Claude-shaped `message_start` usage (e.g. a
    // `muxcode`-catalog entry) would otherwise get an invented countdown
    // against a threshold that has never been verified for it — the same
    // reason `canCompact()` below already restricts the manual-compact
    // button to Claude.
    const ctxCountdownText = (): string | null => {
        const t = props.contextTokens;
        const w = props.contextWindow;
        if (t == null || t <= 0 || w == null) return null;
        if (props.providerId !== "claude") return null;
        return compactionCountdownText(t, w, props.autoCompact);
    };

    // Manual compaction: Claude, and Codex on the host only (onCompact's doc), once there's
    // something to compact (Codex: a thread; it reports no context), never mid-turn or twice.
    const offersCompact = (): boolean =>
        props.onCompact != null && (props.providerId === "claude" || (props.providerId === "codex" && !isContainerAgentMode(props.agentMode)));
    const canCompact = (): boolean => {
        if (!offersCompact() || props.loading || props.compacting) return false;
        if (props.providerId === "codex") return !!props.blockAtom?.()?.meta?.["agent:sessionid"];
        return ctxText() != null;
    };
    return { showControls, ctxClass, hasSessionToManage, ctxText, ctxCountdownText, offersCompact, canCompact };
}

/** The seat the pane's meta carries (`agent:seat`, srv), the one the Swarm row and My Agents show. */
const seatOf = (props: AgentComposerStripProps) => readSeatMeta(props.blockAtom?.()?.meta);

/**
 * The agent's role, as the tag every other surface draws (seat-tag.tsx): "Leader · product", and without the
 * qualifier when the row is tight (a steward's second tag stays). An agent with no seat has no slot.
 */
function seatSlot(props: AgentComposerStripProps): Slot {
    return {
        key: SEAT_KEY,
        compact: true,
        render: (compact) => (
            <Show when={seatOf(props)}>
                {(seat) => (
                    <SeatTag
                        class="agent-composer-strip-seat"
                        size="xs"
                        seat={compact() ? { role: seat().role, qualifier: null, steward: seat().steward } : seat()}
                        title={seatTooltipLine(seat())}
                    />
                )}
            </Show>
        ),
    };
}

function runtimeSlot(props: AgentComposerStripProps): Slot {
    return {
        key: "runtime",
        render: () => (
            <AgentRuntimeDropup
                blockId={props.blockId ?? ""}
                blockAtom={props.blockAtom ?? (() => undefined)}
                providerId={props.providerId ?? ""}
                lastReplyModel={props.lastReplyModel}
                contextTokens={props.contextTokens}
                conversationImages={props.conversationImages}
                compactThenSwitch={props.onCompactThenSwitch}
                onMovedToRoute={props.onMovedToRoute}
            />
        ),
    };
}

/** A container agent that is signed in elsewhere still shows its account, when it is known and switchable. */
const accountKnown = (props: AgentComposerStripProps): boolean =>
    props.authStatus === "unknown" && !!props.signInCheckedLater && !!props.canSwitchAccount && !!props.onSwitchAccount;

function authSlot(props: AgentComposerStripProps): Slot {
    return {
        key: "auth",
        compact: true,
        budgets: ACCOUNT_BUDGETS,
        render: (compact, budget) => {
            const authed = () => props.authStatus === "authenticated";
            const hasOthers = () => !!props.canSwitchAccount && !!props.onSwitchAccount;
            // srv holds a switch asked for in a turn until it ends (agent.account.switch).
            const busy = () => !!props.loading || props.compacting != null;
            const canSwitch = () => hasOthers();
            const email = () => (props.runIdentity ? props.runIdentity.email : props.authEmail);
            // `cut` shortens an address: the full form cuts it to 22 characters, the budgeted form starts from the
            // whole address, so an address is cut once, not twice.
            const labelWith = (cut: (email: string) => string) => {
                const base = accountKnown(props)
                    ? (email() ? cut(email()!) : t("composerStrip.account"))
                    : !authed()
                    ? t("composerStrip.notLoggedIn")
                    : email()
                    ? cut(email()!)
                    : unknownAccount(props.providerId).label;
                return props.pendingAccountLabel ? t("composerStrip.switchingLabel", { base, to: cut(props.pendingAccountLabel) }) : base;
            };
            const label = () => labelWith(shortenEmail);
            // The window srv gave the agent to reach a safe point: the time left rides on the label, the whole line
            // is the tooltip, and a click ends the window (the picker would only change a choice already made).
            const remaining = () => props.prepCountdown?.split(" · ").pop();
            const preparing = () => !!props.prepCountdown && !!props.onSwitchNow;
            // Whether there is a time to show. It ticks inside its box, so the label around it is not made again.
            const counting = createMemo(() => !!remaining());
            // Tight: the dot and one letter, the whole label in the tooltip and the accessible name. Signed out
            // keeps a mark of its own, as "N" for "Not logged in" would read as a name.
            // With room to spare it shows the address cut in the middle instead ("taylo…@mail.dev"), by the budget
            // the strip gives it; a switch pending ("a@x → b@y") has no middle form and keeps the letter.
            const shown = () => {
                if (!compact()) return counting() ? <CountdownLabel label={label()} left={remaining()!} /> : label();
                if (props.authStatus === "unauthenticated") return "!";
                const room = props.pendingAccountLabel ? undefined : budget?.();
                return room === undefined ? accountInitial(label()) : fitChipLabel(labelWith((email) => email), room, props.providerId);
            };
            const title = () => {
                if (!authed() && !accountKnown(props)) return hasOthers() ? t("composerStrip.notSignedInSwitch") : t("composerStrip.notSignedInLogin");
                const run = props.runIdentity;
                const kind = run
                    ? runIdentityHow(run)
                    : accountKindLabel(props.providerId, props.authEmail, (k) => t(k === "personal" ? "composerStrip.kindPersonal" : "composerStrip.kindWorkspace"));
                const withKind = (text: string) => (kind ? t("composerStrip.withKind", { text, kind }) : text);
                const base = accountKnown(props)
                    ? (email() ? withKind(t("composerStrip.accountEmail", { email: email()! })) : t("composerStrip.noAccount"))
                    : email()
                    ? withKind(t("composerStrip.signedInAs", { email: email()! }))
                    : run
                    ? t("composerStrip.runUnknownWhy", { how: runIdentityHow(run) })
                    : unknownAccount(props.providerId).why;
                if (props.prepCountdown) {
                    return t("composerStrip.switchingPrep", { base, to: props.pendingAccountLabel ?? t("composerStrip.anotherAccount"), countdown: props.prepCountdown });
                }
                if (props.pendingAccountLabel) return t("composerStrip.switchingPending", { base, to: props.pendingAccountLabel });
                if (!hasOthers()) return base;
                return busy() ? t("composerStrip.switchBusy", { base }) : t("composerStrip.switchIdle", { base });
            };
            return (
                <span
                    class="agent-composer-strip-auth"
                    classList={{
                        "agent-composer-strip-auth--ok": authed(),
                        "agent-composer-strip-auth--bad": props.authStatus === "unauthenticated",
                    }}
                    {...tip(title())}
                >
                    <span class="agent-composer-strip-auth-dot" aria-hidden="true" />
                    <Show when={canSwitch()} fallback={
                            <span role={compact() ? "img" : undefined} aria-label={compact() ? label() : undefined}>
                                {shown()}
                            </span>
                        }>
                        <Button
                            variant="link"
                            class="agent-composer-strip-auth-link"
                            aria-haspopup="menu"
                            aria-label={compact() ? label() : undefined}
                            onClick={(e) => (preparing() ? props.onSwitchNow?.() : props.onSwitchAccount?.(e))}
                        >
                            {shown()}
                        </Button>
                    </Show>
                </span>
            );
        },
    };
}

/** The context reading, its used part in a box of fixed width ("9k / 1.0m" takes the room of "999k / 1.0m"). */
function CtxLabel(props: { text: string | null; short: boolean }): JSX.Element {
    const parts = createMemo((): [string, string] | null => {
        if (props.text == null) return null;
        const shown = props.short ? shortContextText(props.text) : props.text;
        const end = shown.search(/[\s/]/);
        return [shown.slice(0, end), shown.slice(end)];
    });
    return (
        <Show when={parts() != null} fallback={t("composerStrip.session")}>
            <span>
                <span {...figureBox(FIGURE_CH.tokens)}>{parts()?.[0]}</span>
                {parts()?.[1]}
            </span>
        </Show>
    );
}

/** The widest the countdown to auto-compact shows. */
const COUNTDOWN_CH = "~10.0k to auto-compact".length;

/** The account with the time left before it switches. */
function CountdownLabel(props: { label: string; left: string }): JSX.Element {
    return (
        <span>
            {props.label} · <span {...figureBox(FIGURE_CH.time)}>{props.left}</span>
        </span>
    );
}

function ctxSlot(props: AgentComposerStripProps, d: StripDerived): Slot {
    return {
        key: "ctx",
        compact: true,
        // Compact sits on the outer end of whichever side the slot is on: the stylesheet orders it there.
        render: (compact) => {
            const compactBtn = () => (
                <Show when={d.offersCompact()}>
                    <Button
                        density="compact"
                        class="agent-composer-strip-compact-btn"
                        data-strip-button
                        icon={compact() ? "custom@arrows-to-dot" : undefined}
                        aria-label={compact() ? t("composerStrip.compact") : undefined}
                        disabled={!d.canCompact()}
                        title={
                            d.canCompact()
                                ? t("composerStrip.compactTip")
                                : props.compacting
                                    ? t("composerStrip.compacting")
                                    : t("composerStrip.compactWait")
                        }
                        onClick={() => props.onCompact?.()}
                    >
                        {compact() ? undefined : t("composerStrip.compact")}
                    </Button>
                </Show>
            );
            return (
                <>
                    <AgentSessionStats
                        blockId={props.blockId ?? ""}
                        blockAtom={props.blockAtom ?? (() => undefined)}
                        providerId={props.providerId ?? ""}
                        contextTokens={props.contextTokens}
                        contextWindow={props.contextWindow}
                        contextNote={props.contextNote}
                        sessionTotals={props.sessionTotals}
                        ctxClass={d.ctxClass()}
                        title={
                            props.contextTokens != null
                                ? contextTitle(
                                      props.contextTokens,
                                      props.contextWindow,
                                      props.contextNote,
                                      props.autoCompact,
                                      compactionHistoryOf(props),
                                      selfCompactSize(props.providerId),
                                  ) +
                                  // The countdown is not drawn when tight: the tooltip has it.
                                  (compact() && d.ctxCountdownText() ? ` ${d.ctxCountdownText()}` : "")
                                : compactionOnlyTitle(compactionHistoryOf(props))
                        }
                        label={<CtxLabel text={d.ctxText()} short={compact()} />}
                    />
                    <Show when={!compact() && d.ctxCountdownText()}>
                        <span
                            class={`agent-composer-strip-ctx-countdown ${d.ctxClass()}`}
                            classList={{ "agent-composer-strip-ctx-countdown--critical": d.ctxClass().endsWith("critical") }}
                            {...tip(t("composerStrip.countdownTip"))}
                        >
                            <span {...figureBox(COUNTDOWN_CH)}>{d.ctxCountdownText()}</span>
                        </span>
                    </Show>
                    {compactBtn()}
                </>
            );
        },
    };
}

/**
 * The pane's live CPU and memory readout, next to the context reading. A status, not a control: the full
 * "0.0% 66M" while the row has room, a processor icon and the CPU figure when it is tight (the whole reading is
 * its tooltip, and the chip takes focus). The strip adds the slot once the first figures arrive.
 */
function statsSlot(props: AgentComposerStripProps): Slot {
    return {
        key: "stats",
        compact: true,
        render: (compact) => (
            <BlockStatsBadge blockId={props.blockId ?? ""} placement="inline" form={compact() ? "compact" : "full"} />
        ),
    };
}

/** The accessible name and tooltip's lead of the eye: the view when it is not the plain Full one. */
const viewName = (props: AgentComposerStripProps): string => (props.viewChip ? t("composerStrip.viewNamed", { view: props.viewChip }) : t("composerStrip.view"));

/**
 * The eye that opens the View popover: one form on every pane at every width (it has no text to give up, so
 * it never shrinks or leaves the row). A view other than Full names itself in the tooltip and takes the accent colour.
 */
function viewEye(props: AgentComposerStripProps): JSX.Element {
    return (
        <Show when={props.onOpenView}>
            <Button
                variant="link"
                class={clsx("agent-composer-strip-view", props.viewChip && "is-changed")}
                data-strip-button
                data-agent-view-chip
                icon="eye"
                aria-label={viewName(props)}
                aria-haspopup="dialog"
                aria-expanded={props.viewOpen ? "true" : "false"}
                title={t("composerStrip.viewTip", { name: viewName(props) })}
                onClick={() => props.onOpenView?.()}
            />
        </Show>
    );
}

/**
 * The jump arrows, drawn in Shell and left of the eye, at every width: they have no form that leaves them out. Next comes
 * and goes, so a probe always draws it: Shell is given its room at all times, and no item changes line or form with it.
 */
function jumpInStrip(props: AgentComposerStripProps, forProbe: boolean): JSX.Element {
    const upRef = (el: HTMLElement) => {
        if (!forProbe && props.blockId) onCleanup(registerJumpArrow(props.blockId, el));
    };
    return (
        <Show when={props.onJumpPrevious && props.showJumpPrevious?.()}>
            <MessageJumpButtons
                atOldest={props.jumpAtOldest}
                phase={props.jumpPhase}
                onPrevious={() => props.onJumpPrevious?.()}
                onNext={props.onJumpNext && (() => props.onJumpNext?.())}
                showNext={() => forProbe || !!props.showJumpNext?.()}
                upRef={upRef}
            />
        </Show>
    );
}

/** NATIVE / CONTAINER. A stored `agentMode` that is not "container" (the legacy "standalone", or none) is the host. */
function runtimeTag(props: AgentComposerStripProps, short: Accessor<boolean>): JSX.Element {
    return <RuntimeBadge runtime={runtimeKindOfAgentMode(props.agentMode)} size="tag" short={short()} />;
}

/**
 * Measures the tag in both forms. The live tag is drawn inside Shell, and this slot is not placed in a row
 * (`foldLabelWidth`).
 */
function labelProbeSlot(props: AgentComposerStripProps): Slot {
    return {
        key: LABEL_KEY,
        compact: true,
        render: (compact, _budget, forProbe) => (forProbe ? runtimeTag(props, compact) : null),
    };
}

function hostShellSlot(props: AgentComposerStripProps, labelShort: Accessor<boolean>): Slot {
    return {
        key: "hostShell",
        compact: true,
        // Shell (the button) on the outer end, the NATIVE tag (passive) inward, whichever side the slot is on: the
        // stylesheet orders them. No wrapper span: the parts are direct children of the slot's element.
        render: (compact, _budget, forProbe) => {
            // A probe of Shell leaves the tag out: the tag has probes of its own (`labelProbeSlot`).
            const hostBadge = () => (forProbe ? null : runtimeTag(props, labelShort));
            const shellBtn = () => (
                <Button
                    tone="accent"
                    density="compact"
                    class="agent-composer-strip-log-btn"
                    pressed={props.logOpen}
                    icon={compact() ? "terminal" : undefined}
                    aria-label={compact() ? t("composerStrip.shell") : undefined}
                    title={props.logOpen ? t("composerStrip.hideShell") : t("composerStrip.showShell")}
                    onClick={() => props.onToggleLog()}
                >
                    {compact() ? undefined : t("composerStrip.shell")}
                </Button>
            );
            // The jump arrow, then the eye, sit right of the NATIVE / CONTAINER label. None of the three leaves
            // the strip: the label only shortens to its initial (composer-forms.ts).
            return (
                <>
                    {hostBadge()}
                    {jumpInStrip(props, !!forProbe)}
                    {viewEye(props)}
                    {shellBtn()}
                </>
            );
        },
    };
}

// The strip's own real available width, which the lines are chosen for.
// Guarded (`typeof ResizeObserver === "undefined"`) the same way
// every other ResizeObserver use in this codebase is (JSDOM, this
// file's own unit-test environment, has no ResizeObserver at all) —
// the lines fall back to a single one
// whenever `stripWidth()` is still 0, so skipping the observer
// entirely in that environment is correct, not just tolerated.
//
// Observes `.agent-composer-strip-rows` — NOT the outer
// `.agent-composer-strip` (see `refs.stripRef` below) — for two reasons,
// both found via real dev-build screenshot verification at the narrow
// tier (task #48), not by inspection alone:
//
//   - `entry.contentRect` is reported in the element's own LOCAL CSS
//     pixels (unaffected by any CSS `zoom` on an ancestor — e.g. the
//     agent view's own `zoom: 0.8`), while the per-slot widths
//     measured below use `getBoundingClientRect()`, which IS
//     zoom-scaled (viewport-relative). Comparing those two units
//     directly made the "does everything fit on one line" check
//     systematically over-generous under any non-1 ancestor zoom.
//     Reading `getBoundingClientRect()` off the observed element
//     itself instead keeps both sides of that comparison in the same
//     coordinate space regardless of ancestor zoom.
//   - `.agent-composer-strip`'s own `getBoundingClientRect().width` is
//     its BORDER-BOX width, which includes its own horizontal padding
//     (`padding: var(--space-1) var(--space-2)`, 16px total) — slot
//     widths have no padding component, so comparing them against
//     that inflated width overstated how much fits on one line the
//     same way the zoom mismatch above did (reagent P1, PR #2812).
//     `.agent-composer-strip-rows` has no padding/border of its own,
//     so its border-box and content-box widths are identical — its
//     rect gives the real available content width directly, still
//     via `getBoundingClientRect()` for the zoom-consistency reason
//     above.
function useStripWidth(refs: StripRefs): Accessor<number> {
    const [stripWidth, setStripWidth] = createSignal(0);
    onMount(() => {
        if (!refs.rowsRef || typeof ResizeObserver === "undefined") return;
        const ro = new ResizeObserver((entries) => {
            for (const entry of entries) {
                setStripWidth(entry.target.getBoundingClientRect().width);
            }
        });
        ro.observe(refs.rowsRef);
        onCleanup(() => ro.disconnect());
    });
    return stripWidth;
}

// A `getComputedStyle(...)`-read length (e.g. a `column-gap` or CSS
// custom property) is reported in the element's own LOCAL CSS pixels,
// unaffected by an ancestor's CSS `zoom` — the same property that made
// `entry.contentRect` wrong above, for the same reason. Every width in
// this file that feeds a fit/pairing decision is measured via
// `getBoundingClientRect()` instead, which IS zoom-scaled. A raw
// `getComputedStyle` gap value mixed directly into one of those totals
// re-introduces the exact zoom-unit mismatch this file's own Rev 7
// fix eliminated for width — just via the gap term instead (found via
// a real regression report after PR #2812 shipped: the widest tier
// started splitting into 2 lines, and the narrow tier grew MORE
// one-sided rows than necessary, both explained by systematically
// overestimating how much space gaps need). `zoom` applies uniformly
// to a whole subtree, so the ratio measured off ANY element inside it
// (here, the always-mounted `stripRef`) is the correct multiplier for
// a `getComputedStyle` length read anywhere else in that same
// subtree — multiply by this wherever the two measurement styles mix.
const zoomRatio = (refs: StripRefs): number => {
    if (!refs.stripRef || !refs.stripRef.clientWidth) return 1;
    return refs.stripRef.getBoundingClientRect().width / refs.stripRef.clientWidth;
};

/** The column-gap between a row's slots, in the same zoomed pixels as the measured widths. */
const stripGap = (refs: StripRefs): number =>
    refs.rowsRef ? (parseFloat(getComputedStyle(refs.rowsRef).getPropertyValue("--space-2")) || 8) * zoomRatio(refs) : 8;

// Re-measures every current slot whenever the pool changes shape OR
// any slot's own content changes width (`slots()` recomputing, or the
// watcher below; a figure ticking inside its box does neither). Each
// child's OWN width is zone-independent (neither -controls nor
// -right applies any width-affecting rule to children beyond
// flex-wrap), but the GAP BETWEEN a multi-child slot's own children
// (e.g. ctx's 3 sub-elements, hostShell's 2) is not — reagent P2 on
// PR #2808: summing only `getBoundingClientRect().width` ignored the
// real `gap` the current zone applies between them, systematically
// under-measuring multi-child slots by ~1-2 gaps' worth of pixels.
// Reading the
// wrapper's own PARENT's computed `column-gap` (not a hardcoded
// `--space-1`/`--space-1-5` constant, which would silently drift if
// the SCSS values ever change) gets the real value for whichever
// zone this slot currently sits in. This converges to a stable split
// after one settle pass instead of oscillating between two different
// "correct" widths.
//
// Also depends on `stripWidth()` — regression found post-merge: a
// slot's OWN rendered width isn't purely a function of its content;
// this file's own SCSS shed-content query (`.agent-composer-strip-
// auth` collapsing to
// `display:none` below a container-width threshold) makes it a
// function of the CONTAINER width too. Without this dependency, a
// pure resize crossing a shed threshold never re-ran this effect —
// `slots()` (prop-driven) hadn't changed — so `slotWidths` kept
// whatever a slot's width was BEFORE it got shed, indefinitely, until
// some unrelated prop happened to retrigger a remeasurement. The
// Codex P1 shed-slot fix (which excludes zero-width slots from
// pairing) never even ran for a slot that measurement never told it
// was zero.
function useSlotWidths(slots: Accessor<Slot[]>, stripWidth: Accessor<number>, refs: StripRefs): Accessor<Record<string, number>> {
    const [slotWidths, setSlotWidths] = createSignal<Record<string, number>>({}, { equals: sameWidths });
    // What a slot says can change with nothing the slots are built from changing (the model button's warning
    // arriving after its pane was drawn): it is measured again when its content is, once a frame at most. A figure
    // ticking inside its box moves nothing, and reading widths for it would force a layout on every tick.
    const [edited, noteEdit] = createSignal(undefined, { equals: false });
    let frame: number | undefined;
    const remeasure = () => {
        frame = undefined;
        noteEdit(undefined);
    };
    const changed = (records: MutationRecord[]) => {
        if (!onlyFiguresChanged(records)) frame ??= requestAnimationFrame(remeasure);
    };
    const watcher = typeof MutationObserver === "undefined" ? undefined : new MutationObserver(changed);
    onCleanup(() => {
        watcher?.disconnect();
        if (frame !== undefined) cancelAnimationFrame(frame);
    });
    createEffect(() => {
        stripWidth();
        edited();
        watcher?.disconnect();
        const keys = slots().map((s) => s.key);
        const widths: Record<string, number> = {};
        for (const key of keys) {
            const el = refs.measureRefs[key];
            if (!el) continue;
            watcher?.observe(el, { childList: true, characterData: true, characterDataOldValue: true, subtree: true });
            parkSlot(refs.rowsRef, el);
            const children = Array.from(el.children);
            let total = 0;
            for (const child of children) {
                total += child.getBoundingClientRect().width;
            }
            if (children.length > 1 && el.parentElement) {
                // `* zoomRatio()` — see that function's own doc comment;
                // `columnGap` is a `getComputedStyle` (local/unzoomed)
                // read, but `total` above is built from
                // `getBoundingClientRect()` (zoomed) sums.
                const gapPx = (parseFloat(getComputedStyle(el.parentElement).columnGap) || 0) * zoomRatio(refs);
                total += gapPx * (children.length - 1);
            }
            // Beside a seat tag the model button can be measured while a row it shares has cut its label short (a pane
            // as it first lays out, or as the tag arrives). Kept, that width pairs it with whatever only fits because it
            // is cut, and the account gives up its words to join it. So it counts at its whole label, up to the strip.
            const cut = key === "runtime" && keys.includes(SEAT_KEY) ? labelCutOff(el) * zoomRatio(refs) : 0;
            if (cut > 0) total = Math.min(total + cut, stripWidth() || Infinity);
            // Rounded up, never to the nearest: a width reported short makes the fit check optimistic, and the row's
            // own CSS wrap then breaks a few px before the JS split does.
            widths[key] = Math.ceil(total);
        }
        setSlotWidths(widths);
    });
    return slotWidths;
}

const sameWidths = (a: Record<string, number>, b: Record<string, number>): boolean =>
    Object.keys(a).length === Object.keys(b).length && Object.keys(b).every((k) => a[k] === b[k]);

/** How much of the model button's label a squeezed row is cutting off, in the label's own px. */
const labelCutOff = (slot: HTMLElement): number => {
    const label = slot.querySelector<HTMLElement>(".agent-runtime-dropup-trigger-label");
    return label ? Math.max(0, label.scrollWidth - label.clientWidth) : 0;
};

// The slots are rebuilt as their props change; their elements are made once, by key (`createSlotNodes`).
function createSlotMap(slots: Accessor<Slot[]>): Accessor<Map<string, Slot>> {
    return createMemo(() => {
        const map = new Map<string, Slot>();
        for (const s of slots()) map.set(s.key, s);
        return map;
    });
}

function StripView(view: {
    props: AgentComposerStripProps;
    refs: StripRefs;
    lines: Accessor<StripLine[]>;
    nodes: Accessor<ReadonlyMap<string, HTMLElement>>;
    probes: () => JSX.Element;
    onPointed: (on: boolean) => void;
}): JSX.Element {
    return (
        <div
            class="agent-composer-strip"
            classList={{ "agent-composer-strip--expanded": view.props.logOpen }}
            ref={(el) => {
                view.refs.stripRef = el;
                // Listeners, not JSX handlers: the pointer's arrival is not delegated.
                el.addEventListener("pointerenter", () => view.onPointed(true));
                el.addEventListener("pointerleave", () => view.onPointed(false));
            }}
        >
            <StripLines lines={view.lines} nodes={view.nodes} ref={(el) => (view.refs.rowsRef = el)} />
            {view.probes()}
        </div>
    );
}

// ── Component ──────────────────────────────────────────────────────────────

function createSlots(
    props: AgentComposerStripProps,
    d: StripDerived,
    labelShort: Accessor<boolean>,
    account: ReturnType<typeof useHeldAccount<AgentComposerStripProps>>,
): Accessor<Slot[]> {
    // Whether the readout has figures yet: the memo changes once, so the slots are not rebuilt by its ticks.
    const stats = props.blockId ? useBlockStats(props.blockId) : () => null;
    const hasStats = createMemo(() => stats() != null);
    // The same for the seat: a change of role redraws the tag, not the strip.
    const hasSeat = createMemo(() => seatOf(props) != null);
    // And for the context reading, whose figures tick. A provider that reports none still gets the popover (cost and
    // processed tokens) once a turn has reported totals.
    const hasContext = createMemo(() => d.ctxText() != null || d.hasSessionToManage() || props.sessionTotals != null);
    const slots = createMemo((): Slot[] => {
        const out: Slot[] = [];

        if (d.showControls()) out.push(runtimeSlot(props));

        if (hasSeat()) out.push(seatSlot(props));

        // `account.props` are the pane's own, but for the moment after a reload (composer-first-draw.ts).
        if (account.props.authStatus === "authenticated" || account.props.authStatus === "unauthenticated" || accountKnown(props)) out.push(authSlot(account.props));

        if (hasContext()) out.push(ctxSlot(props, d));

        // The CPU and memory readout, after the context reading.
        if (hasStats()) out.push(statsSlot(props));

        // The tag's probe is not a row of its own (filtered out before the layout).
        out.push(labelProbeSlot(props));

        // Read so the slots are measured again when the arrow comes or goes: it is part of Shell's width.
        void props.showJumpPrevious?.();

        // Always present (Shell has no visibility gate).
        out.push(hostShellSlot(props, labelShort));

        return out;
    });
    return slots;
}

export const AgentComposerStrip = (props: AgentComposerStripProps): JSX.Element => {
    const d = createStripDerived(props);

    // Assigned once the forms exist, before the first paint, so the tag's first draw already has its form.
    const labelShort = { current: (() => false) as Accessor<boolean> };
    const account = useHeldAccount(props, () => accountKnown(props));
    const slots = createSlots(props, d, () => labelShort.current(), account);
    // The tag's probe is measured, then folded into Shell. It is not a slot the balancer can move.
    const layoutSlots = createMemo(() => slots().filter((s) => s.key !== LABEL_KEY));

    const refs: StripRefs = { stripRef: undefined, rowsRef: undefined, measureRefs: {} };
    const stripWidth = useStripWidth(refs);
    const slotWidths = useSlotWidths(slots, stripWidth, refs);
    // Which slots show their compact form, from hidden probes of both forms (composer-forms-probes.tsx).
    const forms = useSlotForms(
        slots,
        stripWidth,
        slotWidths,
        (widths) => {
            const folded = foldLabelWidth(widths, widths[LABEL_KEY] ?? 0, stripGap(refs));
            const items = layoutSlots().map((s) => ({ key: s.key, width: folded[s.key] ?? 0 }));
            return lineCost(items.filter((i) => i.width > 0 || i.key === "hostShell"), stripWidth(), stripGap(refs));
        },
        () => stripGap(refs),
    );
    labelShort.current = () => forms.compactKeys().has(LABEL_KEY);
    const slotByKey = createSlotMap(slots);
    const keys = createMemo(() => layoutSlots().map((s) => s.key));
    const [pointed, setPointed] = createSignal(false);
    const lines = createShownLines({
        keys,
        widths: forms.layoutWidths,
        stripWidth,
        // A zoom, a font size or a changed gap changes every width at once: a fresh choice, like a resize.
        metrics: () => {
            const gap = stripGap(refs);
            const font = refs.rowsRef ? getComputedStyle(refs.rowsRef).fontSize : "";
            return { gap, key: `${zoomRatio(refs).toFixed(3)}|${gap.toFixed(1)}|${font}` };
        },
        busy: () => !!props.loading,
        pointed,
        strip: () => refs.stripRef,
    });
    // Agent History shows its arrows where these are (jump-place.ts).
    createEffect(on([lines, forms.layoutWidths, stripWidth], noteStripArranged));
    const nodes = createSlotNodes(
        keys,
        (key) => slotByKey().get(key)?.render(() => forms.compactKeys().has(key), () => forms.budgets()[key]),
        (key, el) => (refs.measureRefs[key] = el),
        (key) => key === "auth" && account.holding(),
    );

    return <StripView props={props} refs={refs} lines={lines} nodes={nodes} probes={forms.probes} onPointed={setPointed} />;
};

AgentComposerStrip.displayName = "AgentComposerStrip";
