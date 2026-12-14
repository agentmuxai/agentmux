// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Connectors tells the person about each way to connect a provider: the plans a sign-in works with, what
 * it is billed against, the key's name and where to get one, and the pages to look at (SPEC_CONNECTORS_EVERY_WAY_TO_CONNECT_2026_11_14.md).
 *
 * This file is the one place a plan name, a key prefix, a price page or a link lives; components read it and write
 * none of it. Every fact carries the page it was read on and the day, and `shown()` drops one that has no source,
 * so a plan name nobody checked can't reach the screen. To change one, re-read its page, then change `value`,
 * `source` and `checked` together.
 */

import type { AccountProvider } from "@/app/view/identity/identity-model";
import { t } from "@/app/i18n/i18n";

/** One checked fact: where it was read and the day it was read there (YYYY-MM-DD). */
export interface Fact<T> {
    value: T;
    source: string;
    checked: string;
}

export interface ConnectOption {
    /** A sign-in AgentMux runs, an account key it stores, or a sign-in the agent's own CLI asks for in its pane. */
    kind: "signin" | "key" | "inside";
    title: string;
    /** One plain sentence: what it is. */
    what: Fact<string>;
    /** The plan names it works with, as the vendor writes them. */
    plans?: Fact<string[]>;
    /** A line about plans the list above leaves out. */
    plansNote?: Fact<string>;
    /** What using it is billed against. */
    billedAgainst?: Fact<string>;
    /** The agent CLIs it signs in. */
    drives?: string[];
    /** For a key: what the vendor calls it, its usual start, the page that makes one. */
    key?: { calledOnVendorSite: string; prefix?: Fact<string>; createAt: Fact<string> };
    /** When to pick this one, in a sentence; left out where there is nothing to pick between. */
    pickWhen?: string;
    /** For a sign-in: the provider id of the CLI AgentMux runs (a key of the provider catalog). */
    cli?: string;
}

export interface Pointer {
    label: string;
    url: Fact<string>;
}

export interface ProviderGuide {
    brand: AccountProvider;
    options: ConnectOption[];
    pointers: Pointer[];
}

/** The day the PR 1 pages were read, and the day the pages added after them were. */
const CHECKED = "2026-11-14";
const CHECKED_2 = "2026-11-16";
const CHECKED_3 = "2026-12-06";
const fact = <T>(value: T, source: string, checked = CHECKED): Fact<T> => ({ value, source, checked });
const read2 = <T>(value: T, source: string): Fact<T> => fact(value, source, CHECKED_2);
const read3 = <T>(value: T, source: string): Fact<T> => fact(value, source, CHECKED_3);
/** A fact said in AgentMux's own words: read through the dictionary each time, so it follows the language. */
const said = (text: () => string, source: string, checked = CHECKED): Fact<string> => ({
    get value() {
        return text();
    },
    source,
    checked,
});

const CLAUDE_PLAN_HELP = "https://support.claude.com/en/articles/11145838-using-claude-code-with-your-pro-or-max-plan";
const CLAUDE_PRICING = "https://claude.com/pricing";
const CLAUDE_KEYS_DOC = "https://platform.claude.com/docs/en/manage-claude/authentication";
const CLAUDE_API_DOC = "https://platform.claude.com/docs/en/api/overview";
const CODEX_AUTH = "https://learn.chatgpt.com/docs/auth";
const CODEX_PRICING = "https://learn.chatgpt.com/codex/pricing";
const CHATGPT_PRICING = "https://chatgpt.com/pricing";
const OPENAI_QUICKSTART = "https://developers.openai.com/api/docs/quickstart";
const GEMINI_README = "https://github.com/google-gemini/gemini-cli";
const GEMINI_AUTH = "https://geminicli.com/docs/get-started/authentication/";
const COPILOT_PLANS = "https://docs.github.com/en/copilot/get-started/plans";
const COPILOT_SIGN_IN = "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/authenticate-copilot-cli";
const GROK_DOCS = "https://docs.x.ai/build/overview";
const GROK_PRICING = "https://grok.com/pricing";
const DEEPSEEK_DOCS = "https://api-docs.deepseek.com";
const DEEPSEEK_PRICING = "https://api-docs.deepseek.com/quick_start/pricing";

export const PROVIDER_GUIDES: ProviderGuide[] = [
    {
        brand: "anthropic",
        options: [
            {
                kind: "signin",
                cli: "claude",
                get title() { return t("providerGuide.claude.signinTitle"); },
                what: said(() => t("providerGuide.claude.signinWhat"), CLAUDE_PLAN_HELP),
                plans: fact(["Claude Pro", "Claude Max", "Claude Ultra"], CLAUDE_PLAN_HELP),
                plansNote: said(() => t("providerGuide.claude.plansNote"), CLAUDE_PRICING),
                billedAgainst: said(
                    () => t("providerGuide.claude.signinCosts"),
                    CLAUDE_PLAN_HELP
                ),
                drives: ["Claude Code"],
                get pickWhen() {
                    return t("providerGuide.claude.signinPick");
                },
            },
            {
                kind: "key",
                get title() { return t("accountCard.kind.apiKey"); },
                what: said(() => t("providerGuide.claude.keyWhat"), CLAUDE_KEYS_DOC),
                billedAgainst: said(
                    () => t("providerGuide.claude.keyCosts"),
                    CLAUDE_PLAN_HELP
                ),
                drives: ["Claude Code"],
                key: {
                    calledOnVendorSite: "API key",
                    prefix: fact("sk-ant-api", CLAUDE_KEYS_DOC),
                    createAt: fact("https://platform.claude.com/settings/keys", CLAUDE_KEYS_DOC),
                },
                get pickWhen() {
                    return t("providerGuide.claude.keyPick");
                },
            },
        ],
        pointers: [
            { get label() { return t("providerGuide.link.pricing"); }, url: fact(CLAUDE_PRICING, CLAUDE_PRICING) },
            { get label() { return t("providerGuide.link.rateLimits"); }, url: fact("https://platform.claude.com/usage/limits", CLAUDE_API_DOC) },
            { get label() { return t("providerGuide.link.spendLimits"); }, url: fact("https://platform.claude.com/settings/spend-limits", CLAUDE_API_DOC) },
        ],
    },
    {
        brand: "openai",
        options: [
            {
                kind: "signin",
                cli: "codex",
                get title() { return t("providerGuide.codex.signinTitle"); },
                what: said(() => t("providerGuide.codex.signinWhat"), CODEX_AUTH),
                plans: fact(
                    ["ChatGPT Free", "ChatGPT Go", "ChatGPT Plus", "ChatGPT Pro", "ChatGPT Business", "ChatGPT Edu", "ChatGPT Enterprise"],
                    CODEX_PRICING
                ),
                plansNote: said(() => t("providerGuide.codex.plansNote"), CHATGPT_PRICING),
                billedAgainst: said(() => t("providerGuide.codex.signinCosts"), CODEX_AUTH),
                drives: ["Codex CLI"],
                get pickWhen() {
                    return t("providerGuide.codex.signinPick");
                },
            },
            {
                kind: "key",
                get title() { return t("accountCard.kind.apiKey"); },
                what: said(() => t("providerGuide.codex.keyWhat"), CODEX_AUTH),
                billedAgainst: said(
                    () => t("providerGuide.codex.keyCosts"),
                    CODEX_PRICING
                ),
                drives: ["Codex CLI"],
                key: {
                    calledOnVendorSite: "API key",
                    createAt: fact("https://platform.openai.com/api-keys", OPENAI_QUICKSTART),
                },
                get pickWhen() {
                    return t("providerGuide.codex.keyPick");
                },
            },
        ],
        pointers: [
            { get label() { return t("providerGuide.link.chatgptPlans"); }, url: fact(CHATGPT_PRICING, CHATGPT_PRICING) },
            { get label() { return t("providerGuide.link.codexPlans"); }, url: fact(CODEX_PRICING, CODEX_PRICING) },
            { get label() { return t("providerGuide.link.apiBilling"); }, url: fact("https://platform.openai.com/account/billing/overview", OPENAI_QUICKSTART) },
        ],
    },
    {
        // The Google tile connects Gmail, Calendar and Drive; Google's coding agents sign in inside the agent.
        brand: "google",
        options: [
            {
                kind: "inside",
                get title() { return t("providerGuide.gemini.title"); },
                what: said(
                    () => t("providerGuide.gemini.what"),
                    GEMINI_README
                ),
                plans: fact(["Gemini API key", "Gemini Enterprise", "Gemini Code Assist"], GEMINI_AUTH),
                key: {
                    calledOnVendorSite: "Gemini API key",
                    createAt: fact("https://aistudio.google.com/apikey", GEMINI_AUTH),
                },
                get pickWhen() {
                    return t("providerGuide.gemini.pick");
                },
            },
        ],
        pointers: [],
    },
    {
        // GitHub's tile connects the GitHub App and a token (github-account-copy.ts); Copilot CLI signs in inside the agent.
        brand: "github",
        options: [
            {
                kind: "inside",
                get title() { return t("providerGuide.copilot.title"); },
                what: said(
                    () => t("providerGuide.copilot.what"),
                    COPILOT_SIGN_IN, CHECKED_2
                ),
                plans: read2(
                    ["Copilot Free", "Copilot Student", "Copilot Pro", "Copilot Pro+", "Copilot Max", "Copilot Business", "Copilot Enterprise"],
                    COPILOT_PLANS
                ),
                plansNote: said(() => t("providerGuide.copilot.plansNote"), COPILOT_PLANS, CHECKED_2),
                billedAgainst: said(() => t("providerGuide.copilot.costs"), COPILOT_PLANS, CHECKED_2),
                drives: ["GitHub Copilot CLI"],
            },
        ],
        pointers: [{ get label() { return t("providerGuide.link.copilotPlans"); }, url: read2(COPILOT_PLANS, COPILOT_PLANS) }],
    },
    {
        // xAI has no account to connect here: Grok Build asks for its own sign-in.
        brand: "xai",
        options: [
            {
                kind: "inside",
                get title() { return t("providerGuide.grok.title"); },
                what: said(
                    () => t("providerGuide.grok.what"),
                    GROK_PRICING, CHECKED_3
                ),
                plans: read3(["Free", "Plus", "Premium", "Super", "Ultra"], GROK_PRICING),
                plansNote: said(() => t("providerGuide.grok.plansNote"), GROK_PRICING, CHECKED_3),
                billedAgainst: said(() => t("providerGuide.grok.costs"), GROK_PRICING, CHECKED_3),
                drives: ["Grok Build"],
            },
        ],
        pointers: [
            { get label() { return t("providerGuide.link.grokDocs"); }, url: read2(GROK_DOCS, GROK_DOCS) },
            { get label() { return t("providerGuide.link.plans"); }, url: read3(GROK_PRICING, GROK_PRICING) },
        ],
    },
];

/** A key an agent that is not one of the tiles asks for, and the vendor page that makes one. */
export interface AgentKeyPointer {
    label: string;
    createAt: Fact<string>;
    /** What the vendor says about it (its start, how it is paid for). */
    notes: Fact<string>[];
}

/** An agent with no tile of its own: one line on how it signs in, from the page that says so. Its name and its
 *  docs link come from the agent catalog (providers/catalog.ts), so a rename or a new link is one change there. */
export interface OtherAgent {
    /** The agent's id in the catalog. */
    id: string;
    /** What its own docs say about signing in or giving it a key. */
    line: Fact<string>;
    /** For an agent that runs on a model vendor's key: where that key is made (a test holds it to the vendor the catalog names). */
    key?: AgentKeyPointer;
}

const DEEPSEEK_KEY: AgentKeyPointer = {
    get label() { return t("providerGuide.deepseek.keyLabel"); },
    createAt: read2("https://platform.deepseek.com/api_keys", DEEPSEEK_DOCS),
    notes: [said(() => t("providerGuide.deepseek.keyNote"), DEEPSEEK_PRICING, CHECKED_2)],
};

/** The agents under "Other agents", in the order the list shows them. Each line says only what that agent's own page says:
 *  some prompt the first time they run, some have a command that does it. */
export const OTHER_AGENTS: OtherAgent[] = [
    {
        id: "muse",
        line: said(() => t("providerGuide.other.muse"), "https://dev.meta.ai/docs/muse-code", CHECKED_2),
    },
    {
        id: "dsh",
        line: said(() => t("providerGuide.other.dsh"), "https://github.com/deepseek-ai/deepseek-harness", CHECKED_2),
        key: DEEPSEEK_KEY,
    },
    {
        id: "pi",
        line: said(() => t("providerGuide.other.pi"), "https://github.com/badlogic/pi-mono", CHECKED_2),
    },
    {
        id: "opencode",
        line: said(() => t("providerGuide.other.opencode"), "https://opencode.ai/docs/", CHECKED_2),
    },
];

export function guideFor(brand: AccountProvider): ProviderGuide | undefined {
    return PROVIDER_GUIDES.find((g) => g.brand === brand);
}

/** The option a chooser mode stands for: "oauth" is the guide's sign-in, "key" its key. */
export function optionForMode(guide: ProviderGuide | undefined, mode: "oauth" | "key"): ConnectOption | undefined {
    return guide?.options.find((o) => o.kind === (mode === "oauth" ? "signin" : "key"));
}

/** A fact that may be shown: it names an https page it was read on and the day. Anything else is left out. */
export function shown<T>(f: Fact<T> | undefined): Fact<T> | undefined {
    if (!f || !f.source.startsWith("https://") || !/^\d{4}-\d{2}-\d{2}$/.test(f.checked)) return undefined;
    return f;
}

/** The sentence a source tip says. */
export const sourceTip = (f: Fact<unknown>): string => t("providerGuide.source", { source: f.source, checked: f.checked });
