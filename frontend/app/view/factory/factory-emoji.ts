// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The picture beside each step of a factory: by the step's id in its template, else by its name (a step renamed on its board
// keeps its id), else a plain mark.

const BY_ID: Record<string, string> = {
    backlog: "📥",
    research: "🔍",
    specd: "📝",
    progress: "🔨",
    needs: "🙋",
    review: "👀",
    merged: "🔀",
    released: "🚀",
    doing: "🔨",
    done: "🏁",
    ideas: "💡",
    drafting: "✍️",
    edit: "✏️",
    live: "🌐",
    inventory: "📋",
    characterize: "🔬",
    porting: "🚚",
    parity: "⚖️",
    cutover: "🔌",
    retired: "📦",
    capture: "📌",
    digest: "🧠",
    filed: "🗂️",
    questions: "❓",
    gathering: "📚",
    outline: "🗺️",
    writing: "✍️",
    accepted: "👍",
    published: "📰",
    new: "📨",
    triage: "🩺",
    answering: "💬",
    resolved: "✅",
};

export function stageEmoji(id: string, name = ""): string {
    return BY_ID[id] ?? BY_ID[name.trim().toLowerCase()] ?? "🔹";
}
