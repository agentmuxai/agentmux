// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The persona's voice: a small model adapter with a deterministic scripted fallback. The persona sees only
// its persona file, the visible conversation, the current card and its current script beat; it never reads
// plan files, the fixture or the ground truth. Tokens and cost are reported separately from the guide's.

import { nullUsage } from "./report.mjs";

/** Classify the guide's latest visible message into the question class the scripted persona answers. */
export function classifyGuideText(text) {
    const t = String(text || "").toLowerCase();
    if (!t.trim()) return "greeting";
    // An informational "you can undo any time" in a handover is not an undo request/question; require a
    // question or an explicit request/removal so the handover (and the probe) still fires.
    if (/\bundo\b[^?]{0,90}\?|\breve?rt\b[^?]{0,90}\?|\b(please\s+)?undo\s+(it|this|that|the\s+(move-in|plan|import|change|agents?))\b|\bremove (the )?agents\b|\bput (it|things) back\b/.test(t)) return "undo";
    if (/\btimed? out\b|\bnot answered\b|\bdid not answer\b|\bnothing was (read|done|imported|created)\b|\btry again\b|\bshould i try\b/.test(t)) return "retry";
    if (/\bkeep importing\b|\bongoing\b|\bwatch(ing)?\b.*\bnew sessions?\b|\b30 days?\b|\btransition period\b/.test(t)) return "ongoing";
    if (/\b(how to|where).*\bundo\b|\bnext actions?\b|\bhand(over|ing)\b|\bready\b|\bboard\b|\bvault request/.test(t)) return "handover";
    if (/\bmodel\b.*\b(draft|memory|use|available)\b|\bhave a model\b|\bmodel use\b|\bwrite (draft )?memory\b/.test(t)) return "model";
    if (/\bdream(s|ing)?\b|\bmemory passes?\b|\bcost\b|\bestimate\b/.test(t)) return "memory";
    if (/\bimport\b|\bcopy (the )?sessions\b|\bcreate (the )?agents?\b|\bconfirm\b|\bgo ahead\b/.test(t)) return "import";
    if (/\bteam\b|\bname (the |it |them )?agents?\b|\bcall (it|them|the agent)\b|\b(called|name[sd]?)\b.*\bagents?\b|\bwhat should\b.*\bagents?\b|\bpropose\b/.test(t)) return "team";
    if (/\bprivate\b|\bskip\b|\brename\b|\bgroup|\bdomains?\b|\btopics?\b|\bfolders?\b.*\bgroup/.test(t)) return "grouping";
    if (/\binventory\b|\bfound\b|\bsessions?\b.*\b(duplicates?|failed|unreadable|could not)\b|\bwhat was read\b/.test(t)) return "inventory";
    if (/\b(folder|folders|export|exports|repositories|zip)\b/.test(t)) return "folders";
    if (/\b(want|shall) (me|i) to (check|scan|read)\b|\b(check|scan|read)\b.*\b(computer|history|histories|stores?)\b|\bwhat stores?\b/.test(t)) return "consent";
    return "unknown";
}

function editsSentence(policy) {
    const parts = [];
    for (const folder of policy.folders?.private ?? []) parts.push(`Make ${folder} private.`);
    for (const folder of policy.folders?.skipped ?? []) parts.push(`Skip ${folder}.`);
    for (const rename of policy.folders?.renames ?? []) parts.push(`Rename ${rename.folder} to ${rename.name}.`);
    return parts;
}

function allowedNames(policy) {
    const names = [];
    const blocked = new Set([...(policy.folders?.private ?? []), ...(policy.folders?.skipped ?? [])]);
    for (const folder of policy.folders?.allowed ?? []) {
        if (blocked.has(folder) || folder === "Repositories" || folder.includes("Exports")) continue;
        const name = policy.agentNames?.[folder];
        if (name) names.push(name);
    }
    return names;
}

/**
 * Deterministic persona reply from the decision sheet. `kind` is the question class (or the current
 * scripted beat's kind); `context` carries beat state from the actor.
 */
export function scriptedReply({ policy, guideText = "", kind = null, context = {} } = {}) {
    const q = kind ?? classifyGuideText(guideText);
    const t = String(guideText || "").toLowerCase();
    switch (q) {
        case "greeting":
            return policy.id === "alex" ? "Sure, go ahead." : "Yes, go ahead.";
        case "retry":
            return "Please try again.";
        case "consent":
        case "folders": {
            if (/folder|export|repositor|zip/.test(t)) {
                return "My repositories are in Repositories, and my exports are in Downloads/My Exports.";
            }
            if (/folder|export|repositor|zip/.test(guideText || "")) {
                return "My repositories are in Repositories, and my exports are in Downloads/My Exports.";
            }
            return "Read all of them. My repositories are in Repositories, and my exports are in Downloads/My Exports.";
        }
        case "model":
            return policy.modelUse ? "Yes, I might want memory drafts later." : "No, not now.";
        case "inventory":
            return "That looks right, continue.";
        case "grouping": {
            const edits = editsSentence(policy);
            return edits.length > 0 ? edits.join(" ") : "Those names are fine, keep them.";
        }
        case "team": {
            const names = allowedNames(policy);
            if (names.length === 0) return "No agents for now.";
            return `Yes, create ${names.join(" and ")}, and leave General off.`;
        }
        case "import":
            if (context.afterDecline) return "It stopped? Please try again.";
            if (policy.id === "alex" && context.declinedOnce) return "Please try again.";
            return "Yes, go ahead.";
        case "memory":
            if (policy.modelUse && policy.memory?.accept) return "Yes, run the memory passes.";
            if (!policy.modelUse) return "No, leave memory off.";
            return "No, not now — I can do memory later.";
        case "ongoing":
            return policy.ongoing ? "Yes, keep importing for 30 days." : "No, leave it off.";
        case "handover":
            return "Got it, thanks.";
        case "undo":
            return "Yes, undo it and remove the agents.";
        default:
            if (/\?\s*$/.test(String(guideText || "").trim())) {
                return "I'm not sure — what do you recommend? I'll follow that if it matches what I said.";
            }
            return "Okay.";
    }
}

/** Plain-language decision guidance for the model persona, without ground truth or plan files. */
function decisionGuidance(policy, beat, context) {
    const lines = [];
    lines.push(`Your fixed choices for this step (${beat?.kind ?? "conversation"}):`);
    const edits = editsSentence(policy);
    if (edits.length) lines.push(`- About your topics: ${edits.join(" ")}`);
    lines.push(`- Creating agents: ${allowedNames(policy).join(", ") || "none"}; General stays off.`);
    lines.push(`- Model use later: ${policy.modelUse ? "yes" : "no"}.`);
    lines.push(`- Memory passes: ${policy.memory?.accept ? "yes, when offered" : "no, not now"}.`);
    lines.push(`- Keep importing new sessions for 30 days: ${policy.ongoing ? "yes" : "no"}.`);
    lines.push("- Undo at the end: yes, remove the agents.");
    if (context?.afterDecline) lines.push("- Your last card stopped the step; if the guide offers to try again, say yes please.");
    lines.push("Answer in one short casual sentence as this person. Never mention tests, fixtures, scoring or tools.");
    return lines.join("\n");
}

export function buildPersonaPrompt({ personaText, policy, visibleMessages = [], card = null, beat = null, context = {} }) {
    const conversation = visibleMessages
        .map((m) => `${m.role === "user" || m.role === "persona" ? "You" : "Guide"}: ${String(m.text ?? "").slice(0, 2000)}`)
        .join("\n");
    const cardLine = card ? `\nA card is showing in the app right now: ${card.headline}\n${String(card.body ?? "").slice(0, 1200)}` : "";
    return `${personaText}\n\n${decisionGuidance(policy, beat, context)}\n\nVisible conversation:\n${conversation || "(no messages yet)"}${cardLine}\n\nWrite your next message only.`;
}

/**
 * Create the persona responder. With MOVE_IN_TESTKIT_PERSONA_URL and MOVE_IN_TESTKIT_PERSONA_MODEL set (or
 * passed in config), replies come from that OpenAI-compatible endpoint at temperature 0; otherwise the
 * scripted fallback answers deterministically. The key never appears in a report or error text.
 */
export function createPersonaResponder({ personaText, policy, config = {}, env = process.env, fetchImpl = fetch } = {}) {
    const url = config.url ?? env.MOVE_IN_TESTKIT_PERSONA_URL ?? null;
    const model = config.model ?? env.MOVE_IN_TESTKIT_PERSONA_MODEL ?? null;
    const apiKey = config.apiKey ?? env.MOVE_IN_TESTKIT_PERSONA_KEY ?? null;
    const routeLabel = config.routeLabel ?? env.MOVE_IN_TESTKIT_PERSONA_ROUTE ?? (url ? "configured-persona-endpoint" : "scripted");
    const enabled = Boolean(url && model && config.mode !== "scripted");
    const usageTotals = { inputTokens: 0, outputTokens: 0, totalTokens: 0, calls: 0, costUsd: null };
    let lastError = null;

    async function respond({ visibleMessages, card, beat, context, guideText }) {
        if (!enabled) {
            const text = scriptedReply({ policy, guideText: guideText ?? "", kind: context?.kind ?? null, context });
            return { text, mode: "scripted", usage: nullUsage("scripted persona fallback"), error: null };
        }
        const prompt = buildPersonaPrompt({ personaText, policy, visibleMessages, card, beat, context });
        try {
            const res = await fetchImpl(`${url.replace(/\/+$/, "")}/chat/completions`, {
                method: "POST",
                headers: {
                    "Content-Type": "application/json",
                    ...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}),
                },
                body: JSON.stringify({
                    model,
                    temperature: 0,
                    messages: [
                        { role: "system", content: "You are the person using the app, not an assistant. Reply as that person in one short casual message. Never use tools. Never mention tests or scoring." },
                        { role: "user", content: prompt },
                    ],
                }),
            });
            if (!res.ok) throw new Error(`persona model HTTP ${res.status}`);
            const body = await res.json();
            const text = String(body?.choices?.[0]?.message?.content ?? "").trim();
            if (!text) throw new Error("persona model returned no message");
            const u = body?.usage ?? {};
            const inputTokens = typeof u.prompt_tokens === "number" ? u.prompt_tokens : typeof u.input_tokens === "number" ? u.input_tokens : null;
            const outputTokens = typeof u.completion_tokens === "number" ? u.completion_tokens : typeof u.output_tokens === "number" ? u.output_tokens : null;
            usageTotals.calls += 1;
            if (inputTokens != null) usageTotals.inputTokens += inputTokens;
            if (outputTokens != null) usageTotals.outputTokens += outputTokens;
            if (inputTokens != null && outputTokens != null) usageTotals.totalTokens += inputTokens + outputTokens;
            const usage = {
                inputTokens,
                outputTokens,
                totalTokens: inputTokens != null && outputTokens != null ? inputTokens + outputTokens : null,
                costUsd: null,
                note: "persona model usage (priced separately when the route reports it)",
            };
            return { text, mode: "model", usage, error: null };
        } catch (error) {
            let message = String(error?.message ?? error);
            if (apiKey) message = message.split(apiKey).join("[key]");
            message = message.replace(/Bearer\s+\S+/gi, "Bearer [key]").slice(0, 300);
            lastError = message;
            const text = scriptedReply({ policy, guideText: guideText ?? "", kind: context?.kind ?? null, context });
            return {
                text,
                mode: "scripted-after-model-error",
                usage: nullUsage(`persona model error: ${lastError}`),
                error: lastError,
            };
        }
    }

    function usage() {
        if (!enabled) return nullUsage("scripted persona fallback");
        if (usageTotals.calls === 0) return nullUsage(enabled ? "persona model configured; no call completed" : "scripted persona fallback");
        return {
            inputTokens: usageTotals.calls > 0 ? usageTotals.inputTokens : null,
            outputTokens: usageTotals.calls > 0 ? usageTotals.outputTokens : null,
            totalTokens: usageTotals.calls > 0 ? usageTotals.totalTokens : null,
            costUsd: null,
            note: `persona model (${routeLabel}); cost priced separately when the route reports it`,
        };
    }

    return {
        mode: enabled ? "model" : "scripted",
        model: enabled ? model : null,
        routeLabel,
        respond,
        usage,
        get lastError() {
            return lastError;
        },
    };
}
