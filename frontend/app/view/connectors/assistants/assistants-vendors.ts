// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The assistants a person can connect, as the connect card shows them: the name, what to do in that assistant's own
// settings, its data policy and the two marks the spec asks for (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 1A and
// 2A step 2): "public work only" for the vendors whose data terms have not been read, and "may not work yet" for a vendor
// no live session has proved. Each is data: a vendor is added or verified by changing this table and the words.

import { t } from "@/app/i18n/i18n";

export interface AssistantVendor {
    id: string;
    name: () => string;
    /** What to do in the assistant's own settings, in its words. */
    /** `address`: the one shown beside the steps, for a step that depends on it. */
    steps: (address?: string) => string;
    /** The vendor's own page on what it does with what it is sent. */
    policyUrl: string;
    /** Its data terms have not been read: it is offered public work only. */
    publicOnly: boolean;
    /** A live session has proved it. Until then the card says it may not work yet. */
    verified: boolean;
    /** The vendor id `AssistantMintCommand` sends, for a vendor that takes a header. */
    tokenVendor?: string;
}

/** What to call the connector: a staging address gets a name of its own, so it can sit beside the ordinary one. */
function connectorName(address?: string): string {
    return address?.includes(".staging.agentmux.ai") ? "AgentMux Staging" : "AgentMux";
}

export const ASSISTANT_VENDORS: readonly AssistantVendor[] = [
    { id: "claude", name: () => "Claude", steps: (address) => t("connectors.assistants.vendor.claude.steps", { name: connectorName(address) }), policyUrl: "https://www.anthropic.com/legal/privacy", publicOnly: false, verified: false },
    { id: "chatgpt", name: () => "ChatGPT", steps: () => t("connectors.assistants.vendor.chatgpt.steps"), policyUrl: "https://openai.com/policies/privacy-policy/", publicOnly: false, verified: false },
    { id: "gemini", name: () => "Gemini", steps: () => t("connectors.assistants.vendor.gemini.steps"), policyUrl: "https://policies.google.com/privacy", publicOnly: false, verified: false },
    { id: "grok", name: () => "Grok", steps: () => t("connectors.assistants.vendor.grok.steps"), policyUrl: "https://x.ai/legal/privacy-policy", publicOnly: true, verified: false, tokenVendor: "grok" },
    { id: "muse", name: () => "Meta Muse", steps: () => t("connectors.assistants.vendor.muse.steps"), policyUrl: "https://www.facebook.com/privacy/policy/", publicOnly: true, verified: false, tokenVendor: "muse" },
    { id: "other", name: () => t("connectors.assistants.vendor.otherName"), steps: () => t("connectors.assistants.vendor.other.steps"), policyUrl: "", publicOnly: false, verified: false },
];

/** The name a row shows for a vendor id. An id this build does not know is shown as it is. */
export function vendorName(id: string): string {
    return ASSISTANT_VENDORS.find((v) => v.id === id)?.name() ?? id;
}

/** The assistants whose sign-in AgentMux accepts today. Add an id here when its sign-in opens: its steps then show. */
const SIGN_IN_OPEN: readonly string[] = ["claude"];

/** How an assistant can be connected today: by its own sign-in, only with a connection token, or not yet. */
export type ConnectWay = "sign-in" | "token" | "none";

export function connectWay(vendor: AssistantVendor): ConnectWay {
    if (SIGN_IN_OPEN.includes(vendor.id)) return "sign-in";
    return vendor.tokenVendor ? "token" : "none";
}
