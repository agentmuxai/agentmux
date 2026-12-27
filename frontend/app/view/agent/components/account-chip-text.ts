// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the composer's account chip says, and its hover: the address the agent runs on, or what is known without one. */

import { t } from "@/app/i18n/i18n";

import { accountKindLabel } from "../failure/google-account-kind";
import { addAddressLabel, unknownAccount } from "./account-unknown";
import { type RunIdentity, runIdentityHow } from "./run-identity";
import type { AddressControl } from "./typed-address";

export interface AccountChipProps {
    authStatus?: "authenticated" | "unauthenticated" | "unknown";
    authEmail?: string;
    runIdentity?: RunIdentity;
    providerId?: string;
    pendingAccountLabel?: string;
    prepCountdown?: string;
    signInCheckedLater?: boolean;
    canSwitchAccount?: boolean;
    onSwitchAccount?: (e: MouseEvent) => void;
    loading?: boolean;
    compacting?: unknown;
    address?: AddressControl;
}

/** A container agent that is signed in elsewhere still shows its account, when it is known and switchable. */
export const accountKnown = (props: AccountChipProps): boolean =>
    props.authStatus === "unknown" && !!props.signInCheckedLater && !!props.canSwitchAccount && !!props.onSwitchAccount;

const emailOf = (props: AccountChipProps): string | undefined => (props.runIdentity ? props.runIdentity.email : props.authEmail);

/** The typed address's control: none for a run that signed in with something other than the linked account. */
export const addressControlOf = (props: AccountChipProps): AddressControl | undefined => (props.runIdentity ? undefined : props.address);

/** The chip says "add email": the account has no address at all, and nothing says it is signed out. */
export const canAddAddress = (props: AccountChipProps): boolean =>
    !!addressControlOf(props)?.missing && props.authStatus !== "unauthenticated";

export const switchable = (props: AccountChipProps): boolean => !!props.canSwitchAccount && !!props.onSwitchAccount;

/** The chip's text. `cut` shortens an address, so that each form cuts it once from the whole address. */
export function chipText(props: AccountChipProps, cut: (email: string) => string): string {
    const email = emailOf(props);
    const unnamed = (otherwise: string) =>
        canAddAddress(props) ? addAddressLabel(props.providerId, addressControlOf(props)!.key) : otherwise;
    const base = accountKnown(props)
        ? (email ? cut(email) : unnamed(t("composerStrip.account")))
        : props.authStatus !== "authenticated"
        ? t("composerStrip.notLoggedIn")
        : email
        ? cut(email)
        : unnamed(unknownAccount(props.providerId).label);
    return props.pendingAccountLabel ? t("composerStrip.switchingLabel", { base, to: cut(props.pendingAccountLabel) }) : base;
}

/** The hover before anything about switching: who the agent is signed in as, or why that is not known. */
function signedInText(props: AccountChipProps): string {
    const email = emailOf(props);
    const run = props.runIdentity;
    const kind = run
        ? runIdentityHow(run)
        : accountKindLabel(props.providerId, props.authEmail, (k) => t(k === "personal" ? "composerStrip.kindPersonal" : "composerStrip.kindWorkspace"));
    const withKind = (text: string) => (kind ? t("composerStrip.withKind", { text, kind }) : text);
    if (accountKnown(props)) return email ? withKind(t("composerStrip.accountEmail", { email })) : t("composerStrip.noAccount");
    // A typed address names the account; it is not what the sign-in was proven to be.
    const typed = !!addressControlOf(props)?.value;
    if (email) return withKind(t(typed ? "composerStrip.accountEmail" : "composerStrip.signedInAs", { email }));
    return run ? t("composerStrip.runUnknownWhy", { how: runIdentityHow(run) }) : unknownAccount(props.providerId).why;
}

/** A typed address is never to look like a proven one: the hover says who added it, and that nothing checked it. */
function typedNote(props: AccountChipProps, text: string): string {
    const control = addressControlOf(props);
    if (!control || control.missing) return text;
    const note = control.by ? t("composerStrip.typedByAgent", { agent: control.by }) : t("composerStrip.typedByPerson");
    return `${text}${text.endsWith(".") ? "" : "."} ${note}`;
}

export function chipTitle(props: AccountChipProps): string {
    const others = switchable(props);
    if (props.authStatus !== "authenticated" && !accountKnown(props)) {
        return others ? t("composerStrip.notSignedInSwitch") : t("composerStrip.notSignedInLogin");
    }
    if (canAddAddress(props)) return t("composerStrip.accountAddEmailWhy", { provider: unknownAccount(props.providerId).name });
    const base = signedInText(props);
    if (props.prepCountdown) {
        return t("composerStrip.switchingPrep", { base, to: props.pendingAccountLabel ?? t("composerStrip.anotherAccount"), countdown: props.prepCountdown });
    }
    if (props.pendingAccountLabel) return t("composerStrip.switchingPending", { base, to: props.pendingAccountLabel });
    if (!others) return typedNote(props, base);
    // srv holds a switch asked for in a turn until it ends (agent.account.switch).
    const busy = !!props.loading || props.compacting != null;
    return typedNote(props, busy ? t("composerStrip.switchBusy", { base }) : t("composerStrip.switchIdle", { base }));
}
