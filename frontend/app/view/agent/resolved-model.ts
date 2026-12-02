// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The model the CLI ACTUALLY used for the last reply, next to the one the menu
 * selected (docs/specs/SPEC_RUNTIME_MENU_REMAINING_GAPS_2026_10_01.md §4.3, Stage A).
 *
 * The argv carries an alias (`sonnet`); the CLI resolves it against the account
 * and the provider, and a resolution can differ from what the menu implies (the
 * `sonnet` row read "Sonnet 5.5" while CLI 2.1.280 resolved it to Sonnet 5). The
 * stream reports the resolved id on every main-agent reply, so the menu can say
 * so. This is deliberately conservative: it flags only a different model FAMILY,
 * only when the process was spawned with the selection, and it says what it is
 * (the LAST reply) so a change made since then does not read as a fault.
 */

import type { RuntimeAgreement } from "./process-runtime";

export type ModelFamily = "opus" | "sonnet" | "haiku";

const FAMILIES: ModelFamily[] = ["opus", "sonnet", "haiku"];

/** The family of an alias (`sonnet`) or a concrete id (`claude-sonnet-5-5`); `undefined` for anything else. */
export function modelFamily(model: string | null | undefined): ModelFamily | undefined {
    if (!model) return undefined;
    const m = model.toLowerCase();
    const found = FAMILIES.filter((f) => m.includes(f));
    // "claude-opus-4-sonnet-…" would be two families: no claim.
    return found.length === 1 ? found[0] : undefined;
}

/** Two names for one model: equal, or one is the other's alias (`sonnet`, `claude-sonnet-5-5`). Mirrors srv's `same_model`. */
export function sameModel(a: string | null | undefined, b: string | null | undefined): boolean {
    const norm = (s: string | null | undefined) => (s ?? "").trim().replace(/\[1m\]$/, "").toLowerCase();
    const [x, y] = [norm(a), norm(b)];
    return x !== "" && y !== "" && (x === y || x.includes(y) || y.includes(x));
}

/**
 * The model the last reply came from, when it is not the one the pane is set to run: the id to show instead, or `null`.
 * Only a settled process and a current reply can be judged: while a restart is on its way, or after the setting changed
 * since the reply, the reply is expected to differ.
 */
export function replyMismatch(args: {
    selected: string;
    lastReply: string | null | undefined;
    agreement: RuntimeAgreement["kind"];
}): string | null {
    const { selected, lastReply, agreement } = args;
    if (!lastReply || !selected || agreement === "pending" || agreement === "differs") return null;
    return sameModel(selected, lastReply) ? null : lastReply;
}

export interface LastReplyModel {
    /** One line for the menu. */
    text: string;
    /** The reply's model is in a different family than the selection. */
    differs: boolean;
}

/**
 * What to say about the last reply's model, or `null` for nothing.
 *
 * @param selected   the model the menu shows (alias or id)
 * @param reported   the resolved id on the last main-agent reply
 * @param agreement  whether the process was spawned with the selection
 */
export function lastReplyModel(
    selected: string,
    reported: string | null | undefined,
    agreement: RuntimeAgreement,
): LastReplyModel | null {
    if (!reported) return null;
    const base = `Last reply used ${reported}`;
    const want = modelFamily(selected);
    const got = modelFamily(reported);
    // Only a settled, agreeing process can be contradicted by a reply: while a
    // restart is pending or the process differs, an older reply is expected to differ.
    const judge = agreement.kind === "agrees" && want !== undefined && got !== undefined;
    if (judge && want !== got) {
        return {
            text: `${base}, not ${want}. If you changed the model since, the next reply will show it.`,
            differs: true,
        };
    }
    return { text: base, differs: false };
}


/**
 * What the process is really running, for the Model section of the menu.
 *
 * When the CLI has answered `get_settings` (`effective`), that is the truth for
 * the process that is alive NOW, so it is used and the staleness caveat of
 * "the last reply" does not apply: a different model family, or an effort other
 * than the selected one, is a real mismatch. Without it this falls back to
 * [`lastReplyModel`].
 */
export function runningModelNote(args: {
    selectedModel: string;
    selectedEffort: string;
    /** Whether the selected model takes an effort at all (Haiku does not). */
    effortApplies: boolean;
    effective: { model?: string; effort?: string } | undefined;
    lastReply: string | null | undefined;
    agreement: RuntimeAgreement;
}): LastReplyModel | null {
    const { effective } = args;
    if (!effective?.model) return lastReplyModel(args.selectedModel, args.lastReply, args.agreement);
    // The reply's own model field is what really answered: when it is not the model the CLI reports, the report is
    // only its settings (a container's turns can run past them), so the reply wins.
    if (args.lastReply && !sameModel(effective.model, args.lastReply)) {
        const modelDiffers = replyMismatch({ selected: args.selectedModel, lastReply: args.lastReply, agreement: args.agreement.kind }) !== null;
        const effortDiffers =
            args.agreement.kind === "agrees" && args.effortApplies && effective.effort !== undefined && effective.effort !== args.selectedEffort;
        let text = `Last reply used ${args.lastReply}${modelDiffers ? `, not ${args.selectedModel}` : ""} (the CLI reports ${effective.model})`;
        if (effortDiffers) text += ` · effort ${effective.effort} (not effort ${args.selectedEffort})`;
        return { text, differs: modelDiffers || effortDiffers };
    }

    // Judge only a process that was spawned with the selection: otherwise the
    // drift notice already says what is wrong.
    const judge = args.agreement.kind === "agrees";
    const want = modelFamily(args.selectedModel);
    const got = modelFamily(effective.model);
    const modelDiffers = judge && want !== undefined && got !== undefined && want !== got;
    const effortDiffers =
        judge && args.effortApplies && effective.effort !== undefined && effective.effort !== args.selectedEffort;

    let text = `Running ${effective.model}`;
    if (effective.effort) text += ` · effort ${effective.effort}`;
    const notes: string[] = [];
    if (modelDiffers) notes.push(`not ${want}`);
    if (effortDiffers) notes.push(`not effort ${args.selectedEffort}`);
    if (notes.length > 0) text += ` (${notes.join(", ")})`;
    return { text, differs: notes.length > 0 };
}
