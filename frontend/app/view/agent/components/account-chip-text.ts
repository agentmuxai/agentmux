// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the composer's account chip says, and its hover: the address the agent runs on, or what is known without one. */

import { placeText } from "@/app/deeplinks/place-markup";
import { t } from "@/app/i18n/i18n";

import { accountKindLabel } from "../failure/google-account-kind";
import { addAddressLabel, unknownAccount } from "./account-unknown";
import { type RunIdentity, runIdentityHow } from "./run-identity";
import { type AddressControl, typedNoteText } from "./typed-address";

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
    userName?: string;
    /** The API key that stops the agent: the chip names it, and says it was rejected. */
    keyRejected?: { name: string; service: string } | null;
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
    if (props.keyRejected) return t("composerStrip.keyRejected", { name: props.keyRejected.name });
    const email = emailOf(props);
    const unnamed = (otherwise: string) =>
        canAddAddress(props) ? addAddressLabel(props.providerId) : otherwise;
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
    // A typed address names the account; it is not what the sign-in was proven to be, nor what kind of account it is.
    const typed = !!addressControlOf(props)?.value;
    const kind = run
        ? runIdentityHow(run)
        : accountKindLabel(props.providerId, typed ? undefined : props.authEmail, (k) => t(k === "personal" ? "composerStrip.kindPersonal" : "composerStrip.kindWorkspace"));
    const withKind = (text: string) => (kind ? t("composerStrip.withKind", { text, kind }) : text);
    if (accountKnown(props)) return email ? withKind(t("composerStrip.accountEmail", { email })) : t("composerStrip.noAccount");
    if (email) return withKind(t(typed ? "composerStrip.accountEmail" : "composerStrip.signedInAs", { email }));
    return run ? t("composerStrip.runUnknownWhy", { how: runIdentityHow(run) }) : unknownAccount(props.providerId).why;
}

/**
 * What the hover adds about the linked account: the user name the chip does not show, and that a typed address was
 * never checked. None of it for a run signed in with something else.
 */
function accountNotes(props: AccountChipProps, text: string): string {
    const notes: string[] = [];
    if (!props.runIdentity && props.userName) notes.push(t("composerStrip.userNamed", { name: props.userName }));
    const control = addressControlOf(props);
    if (control && !control.missing) notes.push(typedNoteText(control.by));
    return notes.reduce((out, note) => `${out}${out.endsWith(".") ? "" : "."} ${note}`, text);
}

/** The hover of a signed-in account, before the notes. A click while a switch is prepared switches now, so those come first. */
function signedInTitle(props: AccountChipProps): string {
    const base = signedInText(props);
    if (props.prepCountdown) {
        return t("composerStrip.switchingPrep", { base, to: props.pendingAccountLabel ?? t("composerStrip.anotherAccount"), countdown: props.prepCountdown });
    }
    if (props.pendingAccountLabel) return t("composerStrip.switchingPending", { base, to: props.pendingAccountLabel });
    if (canAddAddress(props)) return t("composerStrip.accountAddEmailWhy", { provider: unknownAccount(props.providerId).name });
    if (!switchable(props)) return base;
    // srv holds a switch asked for in a turn until it ends (agent.account.switch).
    const busy = !!props.loading || props.compacting != null;
    return busy ? t("composerStrip.switchBusy", { base }) : t("composerStrip.switchIdle", { base });
}

export function chipTitle(props: AccountChipProps): string {
    if (props.keyRejected) return placeText("composerStrip.keyRejectedWhy", { provider: props.keyRejected.service });
    if (props.authStatus !== "authenticated" && !accountKnown(props)) {
        return switchable(props) ? t("composerStrip.notSignedInSwitch") : t("composerStrip.notSignedInLogin");
    }
    return accountNotes(props, signedInTitle(props));
}
