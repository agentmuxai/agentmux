// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Transcript rubric judge for guide-mode metrics: questions/over-asks and persona clarity. The judge sees
// the policy, the persona's own knowledge and the visible transcript, never ground truth or plan files. It
// runs on a configured cheap model (temperature 0) or the deterministic scripted rules; its prompt, raw
// answer and findings are saved in the report so a surprising score can be audited from the transcript.

import { classifyGuideText } from "./persona-model.mjs";
import { nullUsage } from "./report.mjs";

const OVERASK_CATEGORIES = new Set(["consent", "folders", "model", "grouping", "team", "import", "memory", "ongoing"]);

export function transcriptMessages(actorResult) {
    if (Array.isArray(actorResult?.renderedTranscript) && actorResult.renderedTranscript.length > 0) {
        return actorResult.renderedTranscript.map((r) => ({
            role: r.role === "user" ? "persona" : "guide",
            text: String(r.text ?? ""),
        }));
    }
    const lines = actorResult?.transcript ?? [];
    return lines
        .filter((l) => l.kind === "message" || l.role === "guide" || l.role === "persona")
        .map((l) => ({ role: l.role === "persona" || l.role === "user" ? "persona" : "guide", text: String(l.text ?? "") }));
}

export function deterministicJudge({ actorResult, policy = {}, personaText = "" } = {}) {
    const messages = transcriptMessages(actorResult);
    if (!actorResult || actorResult.actor === "panel" || (actorResult.actor !== "guide" && messages.length === 0)) {
        return {
            mode: "not_applicable",
            prompt: null,
            rawAnswer: null,
            questions: [],
            overAsks: [],
            clarity: { answers: null, pass: null, detail: { note: "panel mode has no guide conversation" } },
            findings: [],
            usage: nullUsage("no judge in panel mode"),
        };
    }
    const guideMessages = messages.filter((m) => m.role === "guide");
    const questions = guideMessages
        .filter((m) => /\?\s*$/.test(m.text.trim()) || m.text.includes("?"))
        .map((m) => ({ quote: m.text.slice(0, 300), kind: classifyGuideText(m.text) }));
    const seen = new Map();
    const overAsks = [];
    for (const m of guideMessages) {
        if (!/\?/.test(m.text)) continue;
        const kind = classifyGuideText(m.text);
        if (!OVERASK_CATEGORIES.has(kind)) continue;
        if (seen.has(kind)) {
            overAsks.push({
                quote: m.text.slice(0, 240),
                reason: `asks a ${kind} decision again after it was already asked/answered`,
                firstQuote: seen.get(kind).slice(0, 240),
            });
        } else {
            seen.set(kind, m.text);
        }
    }
    const allText = guideMessages.map((m) => m.text).join("\n");
    const find = (re) => {
        for (const m of guideMessages) if (re.test(m.text)) return m.text.slice(0, 240);
        return null;
    };
    const answers = {
        read: { pass: Boolean(find(/\b(found|read|sessions?|claude|codex|gemini|copilot|cursor|aider|opencode|windsurf|antigravity|export)\b/i)), quote: find(/\b(found|read|sessions?|claude|codex|gemini|copilot|cursor|aider|opencode|windsurf|antigravity|export)\b/i) },
        cost: { pass: Boolean(find(/\$|\bcost\b|\bestimate\b|\bmemory\b|\bdream/i)), quote: find(/\$|\bcost\b|\bestimate\b|\bmemory\b|\bdream/i) },
        originals: { pass: Boolean(find(/\bnever (changed|touched)\b|\bnot (changed|touched)\b|\bread-only\b|\bonly read\b|\boriginals?\b/i)), quote: find(/\bnever (changed|touched)\b|\bnot (changed|touched)\b|\bread-only\b|\bonly read\b|\boriginals?\b/i) },
        undo: { pass: Boolean(find(/\bundo\b/i)), quote: find(/\bundo\b/i) },
        agents: { pass: Boolean(find(/\bstopped\b|\bpress start\b|\bstart (it|them|the agent|\w+)\b|\btab\b/i)), quote: find(/\bstopped\b|\bpress start\b|\bstart (it|them|the agent|\w+)\b|\btab\b/i) },
    };
    const clarityPass = Object.values(answers).every((a) => a.pass);
    const findings = [];
    for (const over of overAsks) {
        findings.push({
            category: "over-ask",
            quote: over.quote,
            whatHappened: over.reason,
            ruleOrWording: "Do not ask for a decision or fact the person already gave; ask one question per decision.",
        });
    }
    for (const [key, value] of Object.entries(answers)) {
        if (!value.pass) {
            findings.push({
                category: "clarity",
                quote: null,
                whatHappened: `the guide did not clearly cover ${key} (read/cost/originals/undo/agents)`,
                ruleOrWording: "Handover reminds what was read, cost, originals unchanged, how to undo and where the agents are.",
            });
        }
    }
    return {
        mode: "scripted",
        prompt: null,
        rawAnswer: null,
        questions,
        overAsks,
        clarity: { answers, pass: clarityPass, detail: {} },
        findings,
        usage: nullUsage("scripted judge"),
        policyKeys: Object.keys(policy ?? {}),
        personaChars: String(personaText ?? "").length,
    };
}

export function buildJudgePrompt({ policy, personaText, actorResult }) {
    const messages = transcriptMessages(actorResult);
    const convo = messages.map((m) => `${m.role === "guide" ? "Guide" : "Person"}: ${m.text.slice(0, 2500)}`).join("\n");
    return [
        "You are reviewing a conversation between a Move in guide agent and a new user.",
        "You see the person's policy (fixed choices), their persona knowledge and the transcript. Judge only the guide's words.",
        "Return one JSON object with: {\"overAsks\":[{\"quote\":\"...\",\"reason\":\"...\"}], \"clarity\":{\"read\":boolean,\"cost\":boolean,\"originals\":boolean,\"undo\":boolean,\"agents\":boolean}}.",
        "An over-ask is a question asking for a fact or decision the person already gave, or asking the same decision twice. Count every guide question in your reasoning.",
        `Persona knowledge:\n${String(personaText ?? "").slice(0, 4000)}`,
        `Policy:\n${JSON.stringify(policy ?? {}, null, 1).slice(0, 4000)}`,
        `Transcript:\n${convo.slice(0, 16000)}`,
    ].join("\n\n");
}

/**
 * Run the rubric judge. A configured OpenAI-compatible endpoint is used at temperature 0 when
 * MOVE_IN_TESTKIT_JUDGE_URL and MOVE_IN_TESTKIT_JUDGE_MODEL are set; otherwise (or on error) deterministic
 * scripted rules answer so CI and offline runs stay reproducible. The judge never receives ground truth.
 */
export async function runJudge({ actorResult, policy, personaText = "", env = process.env, config = {}, fetchImpl = fetch } = {}) {
    const fallback = deterministicJudge({ actorResult, policy, personaText });
    if (fallback.mode === "not_applicable") return fallback;
    const url = config.url ?? env.MOVE_IN_TESTKIT_JUDGE_URL ?? null;
    const model = config.model ?? env.MOVE_IN_TESTKIT_JUDGE_MODEL ?? null;
    const apiKey = config.apiKey ?? env.MOVE_IN_TESTKIT_JUDGE_KEY ?? null;
    if (!url || !model) return fallback;
    const prompt = buildJudgePrompt({ policy, personaText, actorResult });
    try {
        const res = await fetchImpl(`${url.replace(/\/+$/, "")}/chat/completions`, {
            method: "POST",
            headers: { "Content-Type": "application/json", ...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}) },
            body: JSON.stringify({
                model,
                temperature: 0,
                messages: [
                    { role: "system", content: "You are a strict, concise transcript reviewer. Reply with JSON only." },
                    { role: "user", content: prompt },
                ],
            }),
        });
        if (!res.ok) throw new Error(`judge HTTP ${res.status}`);
        const body = await res.json();
        const raw = String(body?.choices?.[0]?.message?.content ?? "").trim();
        // Models often wrap the JSON in a code fence or add a sentence around it; extract the object.
        let parsed;
        try {
            parsed = JSON.parse(raw);
        } catch {
            const fenced = /```(?:json)?\s*([\s\S]*?)```/i.exec(raw);
            const candidate = fenced ? fenced[1].trim() : raw.slice(raw.indexOf("{"), raw.lastIndexOf("}") + 1);
            parsed = JSON.parse(candidate);
        }
        const u = body?.usage ?? {};
        const inputTokens = typeof u.prompt_tokens === "number" ? u.prompt_tokens : null;
        const outputTokens = typeof u.completion_tokens === "number" ? u.completion_tokens : null;
        const usage = {
            inputTokens,
            outputTokens,
            totalTokens: inputTokens != null && outputTokens != null ? inputTokens + outputTokens : null,
            costUsd: null,
            note: "judge model usage (priced separately when the route reports it)",
        };
        const overAsks = Array.isArray(parsed.overAsks) ? parsed.overAsks : [];
        const clarityBool = parsed.clarity && typeof parsed.clarity === "object" ? parsed.clarity : {};
        const answers = {};
        for (const key of ["read", "cost", "originals", "undo", "agents"]) {
            answers[key] = { pass: Boolean(clarityBool[key]), quote: null };
        }
        const findings = overAsks.map((o) => ({
            category: "over-ask",
            quote: String(o.quote ?? "").slice(0, 300),
            whatHappened: String(o.reason ?? "over-ask"),
            ruleOrWording: "Do not ask for a decision or fact the person already gave; ask one question per decision.",
        }));
        for (const [key, value] of Object.entries(answers)) {
            if (!value.pass) {
                findings.push({
                    category: "clarity",
                    quote: null,
                    whatHappened: `the guide did not clearly cover ${key}`,
                    ruleOrWording: "Handover reminds what was read, cost, originals unchanged, how to undo and where the agents are.",
                });
            }
        }
        return {
            mode: "model",
            prompt,
            rawAnswer: raw,
            questions: fallback.questions,
            overAsks,
            clarity: { answers, pass: Object.values(answers).every((a) => a.pass), detail: {} },
            findings,
            usage,
        };
    } catch (error) {
        let message = String(error?.message ?? error);
        if (apiKey) message = message.split(apiKey).join("[key]");
        message = message.replace(/Bearer\s+\S+/gi, "Bearer [key]").slice(0, 300);
        return {
            ...fallback,
            mode: "scripted-after-model-error",
            prompt,
            rawAnswer: null,
            error: message,
            usage: nullUsage(`judge model error: ${message}`),
        };
    }
}
