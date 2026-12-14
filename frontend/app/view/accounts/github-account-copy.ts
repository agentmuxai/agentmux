// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the GitHub account choices and details say. There are two ways to give agents GitHub:
// AgentMux's own GitHub App (muxagent, through the AgentMux Cloud sign-in), where agents act as
// muxagent[bot] on the repositories the person installed it on; or a personal access token the person
// adds, where agents act as that person. GitHub has no separate "API key", so a token is one choice
// whatever kind an older account was saved with.

import type { Account } from "@/app/view/identity/identity-model";

import { isBrokeredGithub } from "./oauth-account-state";
import { t } from "@/app/i18n/i18n";

/** The two choices under the GitHub tile. */
export const GITHUB_APP_CHOICE = {
    get title() { return t("githubAccountCopy.appTitle"); },
    get sub() {
        return t("githubAccountCopy.appSub");
    },
};
export const GITHUB_TOKEN_CHOICE = {
    get title() { return t("githubAccountCopy.tokenTitle"); },
    get sub() { return t("githubAccountCopy.tokenSub"); },
};

/** What agents can and can't do through the App (the permissions `github_tokens::permissions_for` asks for). */
export const githubAppCan = (): string =>
    t("githubAccountCopy.appCan");
export const githubAppCannot = (): string => t("githubAccountCopy.appCannot");

/** The Kind select's two GitHub options. */
export const githubAppKindLabel = (): string => t("githubAccountCopy.appKind");
export const githubTokenKindLabel = (): string => t("githubAccountCopy.tokenKind");

/** Whether a GitHub account holds a token the person added (a token, or an older "API key"). */
export function isGithubToken(a: Pick<Account, "provider" | "kind">): boolean {
    return a.provider === "github" && (a.kind === "pat" || a.kind === "api_key");
}

/** The account's kind in words, or null when this account's kind keeps its general label. */
export function githubKindLabel(a: Pick<Account, "provider" | "kind" | "context">): string | null {
    if (isBrokeredGithub(a)) return t("githubAccountCopy.appName");
    return isGithubToken(a) ? githubTokenKindLabel() : null;
}

/** The short form for a card's footer, or null for the general one. */
export function githubKindShort(a: Pick<Account, "provider" | "kind" | "context">): string | null {
    if (isBrokeredGithub(a)) return "GitHub App";
    return isGithubToken(a) ? t("accountForm.kind.token") : null;
}

/** Whether a GitHub account is the App's and still works (srv gives agents the App's tokens only then). */
function appInUse(a: Pick<Account, "provider" | "kind" | "context" | "status">): boolean {
    return isBrokeredGithub(a) && a.status !== "needs_reauth";
}

/**
 * The one sentence at the top of the GitHub section: which way agents reach GitHub now. The App wins
 * when it works (srv routes git and gh through it and keeps the person's login from agents); a token
 * or the person's own OAuth sign-in reaches only the agents it is linked to; with none of these, an agent has the
 * person's own login. A computer with gh-agent is the exception to all of it: gh-agent gives agents their identity
 * there, so that is the status (`ghAgentHere`, from srv: the frontend can't tell).
 */
export function githubStatusLine(
    accounts: readonly Pick<Account, "provider" | "kind" | "context" | "status">[],
    ghAgentHere = false
): string {
    if (ghAgentHere) return githubGhAgentStatus();
    const github = accounts.filter((a) => a.provider === "github");
    if (github.some(appInUse)) {
        return t("githubAccountCopy.statusApp");
    }
    if (github.some(isBrokeredGithub)) {
        return t("githubAccountCopy.statusReconnect");
    }
    if (github.some(isGithubToken)) {
        return t("githubAccountCopy.statusToken");
    }
    // A sign-in made with the person's own OAuth client: its access token reaches the agents it is linked to.
    if (github.some((a) => a.kind === "oauth")) {
        return t("githubAccountCopy.statusOwn");
    }
    return t("githubAccountCopy.statusNone");
}

/** The status on a computer with gh-agent: it gives agents their identity, whichever account is connected. */
export const githubGhAgentStatus = (): string => t("githubAccountCopy.statusGhAgent");

/** One sentence on who agents act as through this account, or null when it isn't one of the two. */
export function githubActsAs(a: Pick<Account, "provider" | "kind" | "context">): string | null {
    if (isBrokeredGithub(a)) {
        return t("githubAccountCopy.actsAsApp");
    }
    if (isGithubToken(a)) {
        const login = a.context?.github_login;
        return login ? t("githubAccountCopy.actsAsLogin", { login }) : t("githubAccountCopy.actsAsYou");
    }
    return null;
}
