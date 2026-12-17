// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A sign-in link another machine's login produced (`identity:signinlink`, srv's `signin_notice`):
 * a notice that stays until closed, with an Open button that opens the link in the browser. The
 * credentials stay on the machine that is signing in; only the link comes here.
 */

import { t } from "@/app/i18n/i18n";
import { getApi } from "@/util/app-api";
import { pushNotification } from "@/app/store/flash-notifications";
import { setNotificationAction } from "@/app/notification/usenotification";
import type { SigninLinkEvent } from "@/types/rpc/SigninLinkEvent";

const PROVIDER_NAMES: Record<string, string> = { claude: "Claude Code", codex: "Codex CLI" };

/** srv accepts only the provider's own hosts before it publishes (`signin_notice`); here only the scheme is rechecked: https, no userinfo. */
export function isSigninLink(url: unknown): url is string {
    if (typeof url !== "string") return false;
    try {
        const u = new URL(url);
        return u.protocol === "https:" && !u.username && !u.password;
    } catch {
        return false;
    }
}

/** Show a link as a notice; ignores anything malformed. */
export function acceptSigninLink(event: Partial<SigninLinkEvent> | null | undefined): void {
    if (!event || !isSigninLink(event.url)) return;
    const url = event.url;
    const provider = PROVIDER_NAMES[event.provider ?? ""] ?? t("signinLink.yourProvider");
    const machine = typeof event.machine === "string" && event.machine ? event.machine : t("signinLink.anotherMachine");
    const code = typeof event.code === "string" && event.code ? event.code : undefined;
    const actionKey = `signin-link:${url}`;
    setNotificationAction(actionKey, () => getApi().openExternal(url));
    pushNotification({
        id: actionKey,
        icon: "fa-right-to-bracket",
        title: t("signinLink.title", { machine, provider }),
        message: code ? t("signinLink.enterCode", { code }) : t("signinLink.signIn"),
        timestamp: new Date().toISOString(),
        type: "info",
        persistent: true,
        // The code and the link run out, so a row of them would be a dead one.
        history: false,
        actions: [{ label: t("swarm.stopped.open"), actionKey, color: "green" }],
    });
}
