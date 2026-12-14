// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An agent's runtime state as a chip: in My Agents and in the Swarm's stopped agents, so one state
// reads the same everywhere (store/agent-runtime.ts has the states).

import { t } from "@/app/i18n/i18n";
import { Pill, type PillTone } from "@/app/element/ui";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { JSX } from "solid-js";

export interface RuntimeChip {
    label: string;
    tone: PillTone;
    icon?: string;
}

const CHIPS: Record<AgentRuntime["state"], RuntimeChip> = {
    stopped: {
        get label() {
            return t("kanbanBoard.agentState.stopped");
        },
        tone: "neutral",
    },
    starting: {
        get label() {
            return t("agentRuntimeChip.starting");
        },
        tone: "neutral",
        icon: "circle-notch",
    },
    idle: {
        get label() {
            return t("kanbanBoard.agentState.idle");
        },
        tone: "ok",
    },
    working: {
        get label() {
            return t("kanbanBoard.agentState.working");
        },
        tone: "error", // red, as in the Swarm
    },
    waiting_on_user: {
        get label() {
            return t("agentRuntimeChip.waitingOnYou");
        },
        tone: "warn",
        icon: "circle-question",
    },
    limited: {
        get label() {
            return t("unavailable.chip.outOfQuota");
        },
        tone: "warn",
    },
    signed_out: {
        get label() {
            return t("kanbanBoard.agentState.signedOut");
        },
        tone: "warn",
    },
    error: {
        get label() {
            return t("agentRuntimeChip.error");
        },
        tone: "error",
    },
};

/** What srv's reason codes (`AgentRuntime.detail`) say, for the chip's tooltip. */
const DETAIL_TEXT: Record<string, string> = {
    get usage_limit() {
        return t("agentRuntimeChip.detail.usageLimit");
    },
    get needs_login() {
        return t("agentRuntimeChip.detail.needsLogin");
    },
    get starts_on_first_message() {
        return t("agentRuntimeChip.detail.startsOnFirstMessage");
    },
    get browser_request() {
        return t("agentRuntimeChip.detail.browserRequest");
    },
};

/** A stopped agent that is wanted running but cannot start: not the same as one stopped on purpose. */
const BLOCKED_CHIP: RuntimeChip = {
    get label() {
        return t("agentRuntimeChip.cantStart");
    },
    tone: "warn",
    icon: "triangle-exclamation",
};

export function runtimeChip(state: AgentRuntime["state"], blocked?: string): RuntimeChip {
    return blocked && state === "stopped" ? BLOCKED_CHIP : CHIPS[state];
}

/** Reads `props.state`, not a destructured `state`: the chip follows the agent from working to idle. */
export function AgentRuntimeChip(props: { state: AgentRuntime["state"]; detail?: string; blocked?: string }): JSX.Element {
    const chip = () => runtimeChip(props.state, props.blocked);
    const title = () => {
        if (props.blocked && props.state === "stopped") return t("agentRuntimeChip.blockedTitle", { reason: props.blocked });
        return props.detail ? (DETAIL_TEXT[props.detail] ?? props.detail) : undefined;
    };
    return (
        <Pill
            tone={chip().tone}
            icon={chip().icon}
            title={title()}
            class={`agent-runtime-chip agent-runtime-chip--${props.state}`}
        >
            {chip().label}
        </Pill>
    );
}
