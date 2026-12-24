// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Block kind metadata — drives the NodeTypeBar chips, inline NodeFields,
// and per-kind default data. One source of truth shared by all node
// components and the validators.

import type { BlockKind } from "./drone-types";
import { t } from "@/app/i18n/i18n";

interface BlockHandleSpec {
    /** xyflow handle id; "in" / "out" by convention. */
    id: string;
    label: string;
    type: "any" | "string" | "number" | "boolean" | "object";
}

interface BlockKindMeta {
    kind: BlockKind;
    /** Unicode emoji shown on the top-bar chip + the node header. */
    emoji: string;
    label: string;
    description: string;
    /** Hex color for the node header strip. */
    color: string;
    /** Default per-kind data fields the node ships with. */
    defaultData: Record<string, unknown>;
    /** xyflow handle definitions for the canvas. */
    inputs: BlockHandleSpec[];
    outputs: BlockHandleSpec[];
}

const BLOCK_REGISTRY: Record<BlockKind, BlockKindMeta> = {
    variables: {
        kind: "variables",
        emoji: "🔢",
        get label() { return t("droneBlocks.variables.label"); },
        get description() {
            return t("droneBlocks.variables.description");
        },
        color: "#a855f7",
        defaultData: {
            entries: [{ name: "example", value: "hello" }],
        },
        inputs: [],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    agent: {
        kind: "agent",
        emoji: "🤖",
        get label() { return t("deeplinks.views.agent"); },
        get description() {
            return t("droneBlocks.agent.description");
        },
        color: "#3b82f6",
        defaultData: {
            // Phase 1.5: forge_agent_id was replaced by AgentRef (#835).
            // The step runs a plain CLI; the folder is the one part of the ref it reads.
            agent_ref: {
                workingDirectory: "",
            },
            task: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    message: {
        kind: "message",
        emoji: "✉️",
        get label() { return t("drone.field.message"); },
        get description() {
            return t("droneBlocks.message.description");
        },
        color: "#06b6d4", // colour: fixed (the block's identity colour)
        defaultData: {
            to: "",
            body: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    task: {
        kind: "task",
        emoji: "📋",
        get label() { return t("drone.field.task"); },
        get description() {
            return t("droneBlocks.task.description");
        },
        color: "#f59e0b", // colour: fixed (the block's identity colour)
        defaultData: {
            title: "",
            body: "",
            target: "",
            board: "",
            task_kind: "drone",
            dedupe: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    notify: {
        kind: "notify",
        emoji: "🔔",
        get label() { return t("droneBlocks.notify.label"); },
        get description() {
            return t("droneBlocks.notify.description");
        },
        color: "#ec4899", // colour: fixed (the block's identity colour)
        defaultData: {
            title: "",
            body: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    app_query: {
        kind: "app_query",
        emoji: "🔎",
        get label() { return t("droneBlocks.appQuery.label"); },
        get description() {
            return t("droneBlocks.appQuery.description");
        },
        color: "#14b8a6", // colour: fixed (the block's identity colour)
        defaultData: {
            query: "muxbus",
            agent: "",
            holder: "",
            state: "",
            pr: "",
            trigger: "",
            job: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    spawn: {
        kind: "spawn",
        emoji: "🚀",
        get label() { return t("droneBlocks.spawn.label"); },
        get description() {
            return t("droneBlocks.spawn.description");
        },
        color: "#8b5cf6", // colour: fixed (the block's identity colour)
        defaultData: {
            leader: "",
            brief: "",
            model: "",
            account: "",
            keep_worker: false,
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    api: {
        kind: "api",
        emoji: "🌐",
        label: "API",
        get description() {
            return t("droneBlocks.api.description");
        },
        color: "#10b981",
        defaultData: {
            method: "GET",
            url: "",
            headers: {},
            body: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    condition: {
        kind: "condition",
        emoji: "🔀",
        get label() { return t("droneBlocks.condition.label"); },
        get description() {
            return t("droneBlocks.condition.description");
        },
        color: "#eab308",
        defaultData: {
            expr: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [
            { id: "true", label: "true", type: "any" },
            { id: "false", label: "false", type: "any" },
        ],
    },
    once: {
        kind: "once",
        emoji: "1️⃣",
        get label() { return t("jobs.fields.trigger.once"); },
        get description() {
            return t("droneBlocks.once.description");
        },
        color: "#f59e0b", // colour: fixed (the block's identity colour)
        defaultData: {
            key: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [
            { id: "true", label: "first", type: "any" },
            { id: "false", label: "seen", type: "any" },
        ],
    },
    approval: {
        kind: "approval",
        emoji: "✋",
        get label() { return t("droneBlocks.approval.label"); },
        get description() {
            return t("droneBlocks.approval.description");
        },
        color: "#ef4444", // colour: fixed (the block's identity colour)
        defaultData: {
            title: "",
            show: [],
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    transform: {
        kind: "transform",
        emoji: "🧮",
        get label() { return t("droneBlocks.transform.label"); },
        get description() {
            return t("droneBlocks.transform.description");
        },
        color: "#14b8a6", // colour: fixed (the block's identity colour)
        defaultData: {
            input: "",
            ops: [],
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    wait: {
        kind: "wait",
        emoji: "⏳",
        get label() { return t("droneBlocks.wait.label"); },
        get description() {
            return t("droneBlocks.wait.description");
        },
        color: "#64748b", // colour: fixed (the block's identity colour)
        defaultData: {
            for: "30m",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    join: {
        kind: "join",
        emoji: "🔗",
        get label() { return t("droneBlocks.join.label"); },
        get description() {
            return t("droneBlocks.join.description");
        },
        color: "#64748b", // colour: fixed (the block's identity colour)
        defaultData: {
            mode: "all",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    run: {
        kind: "run",
        emoji: "⚙️",
        get label() { return t("infoCard.run"); },
        get description() {
            return t("droneBlocks.run.description");
        },
        color: "#a16207", // colour: fixed (the block's identity colour)
        defaultData: {
            command: [],
            timeout_seconds: 300,
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    drone: {
        kind: "drone",
        emoji: "🧩",
        get label() { return t("deeplinks.views.drone"); },
        get description() {
            return t("droneBlocks.drone.description");
        },
        color: "#0ea5e9", // colour: fixed (the block's identity colour)
        defaultData: {
            drone: "",
            inputs: {},
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    foreach: {
        kind: "foreach",
        emoji: "🔁",
        get label() { return t("droneBlocks.foreach.label"); },
        get description() {
            return t("droneBlocks.foreach.description");
        },
        color: "#6366f1", // colour: fixed (the block's identity colour)
        defaultData: {
            items: "",
            body: "",
            max_items: 100,
            on_item_error: "stop",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    mark_gate: {
        kind: "mark_gate",
        emoji: "✅",
        get label() { return t("droneBlocks.markGate.label"); },
        get description() {
            return t("droneBlocks.markGate.description");
        },
        color: "#84cc16", // colour: fixed (the block's identity colour)
        defaultData: {
            task: "",
            gate: "",
            state: "failed",
            hash: "",
            note: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [{ id: "out", label: "out", type: "object" }],
    },
    response: {
        kind: "response",
        emoji: "🏁",
        get label() { return t("droneBlocks.response.label"); },
        get description() {
            return t("droneBlocks.response.description");
        },
        color: "#ef4444",
        defaultData: {
            template: "",
        },
        inputs: [{ id: "in", label: "in", type: "any" }],
        outputs: [],
    },
};

/** Stable list for the NodeTypeBar — chip order is rendering order. */
export const BLOCK_KINDS: BlockKind[] = [
    "variables",
    "agent",
    "message",
    "task",
    "notify",
    "app_query",
    "spawn",
    "api",
    "run",
    "transform",
    "condition",
    "once",
    "join",
    "foreach",
    "wait",
    "drone",
    "approval",
    "mark_gate",
    "response",
];

export function blockMeta(kind: BlockKind): BlockKindMeta {
    return BLOCK_REGISTRY[kind];
}
