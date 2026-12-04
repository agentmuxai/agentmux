// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The card that opens at once when the pointer rests on the Browser pane's Profile button (or the button has
 * keyboard focus): the profile's name and kind, who is driving the pane now, and at most two lines more (auto-approve
 * with its time left, the sites the pane is limited to). It reads only what the pane already holds (the block's meta
 * and the profile list), so it never waits on anything. It is a status the pointer reads: it takes no pointer events,
 * and it goes when the menu opens. It is drawn through the shared hover panel, so it follows chrome zoom.
 */

import { Tooltip } from "@/app/element/tooltip";
import { t as tr } from "@/app/i18n/i18n";
import { agentDisplayName, followAgentNames } from "@/app/store/agent-names";
import type { BrowserProfile } from "@/types/rpc/BrowserProfile";
import { createSignal, For, type JSX } from "solid-js";
import type { BrowserViewModel } from "./browser-model";
import { leftLabel } from "./bypass";

/** What the card says, as plain data: built from the pane's state, then drawn. */
export interface ProfileCardInput {
    identity: { kind: "personal" } | { kind: "incognito" } | { kind: "profile"; id: string };
    /** The named profile, when the identity is one and it still exists. */
    profile?: Pick<BrowserProfile, "name" | "owner_agent" | "agents_allowed">;
    /** The agent driving the pane now (its id), if one is. */
    driver?: string;
    /** The driving agent did not open the pane. */
    tookControl: boolean;
    /** The agent the person took the pane from and has not given it back to (its id). */
    takenFrom?: string;
    paused: boolean;
    /** The sites the driving agent is limited to. */
    allowedOrigins: string[];
    /** Auto-approve while it lasts: whether it has no end, the minutes left, and whether the page is off its sites (so it holds nothing there). */
    autoApprove?: { always: boolean; minutesLeft: number; offSites: boolean };
    /** An agent's id, as a person reads it. */
    agentName: (id: string) => string;
}

export interface ProfileCardRows {
    name: string;
    /** What the profile is: the person's sign-ins, an agent's own profile, Incognito, a shared one. */
    kind: string;
    /** Who is driving the pane now. */
    driver: string;
    /** At most two lines that matter. */
    notes: string[];
}

function profileName(i: ProfileCardInput): string {
    if (i.identity.kind === "incognito") return "Incognito";
    if (i.identity.kind === "profile") return i.profile?.name ?? "A deleted profile";
    return "Personal";
}

function profileKind(i: ProfileCardInput): string {
    if (i.identity.kind === "incognito") return tr("browser.profileCard.kindIncognito");
    if (i.identity.kind === "personal") return tr("browser.profileCard.kindPersonal");
    const p = i.profile;
    if (!p) return tr("browser.profileCard.kindDeleted");
    if (p.owner_agent) return tr("browser.profileCard.kindAgent", { agent: i.agentName(p.owner_agent) });
    return p.agents_allowed ? tr("browser.profileCard.kindShared") : tr("browser.profileCard.kindOwn");
}

function driverLine(i: ProfileCardInput): string {
    if (i.driver) {
        const agent = i.agentName(i.driver);
        if (i.paused) return tr("browser.profileCard.driverPaused", { agent });
        return tr(i.tookControl ? "browser.profileCard.driverTook" : "browser.profileCard.driverAgent", { agent });
    }
    if (i.takenFrom) return tr("browser.profileCard.driverYouTook", { agent: i.agentName(i.takenFrom) });
    return tr("browser.profileCard.driverYou");
}

/** What the card says about a pane, read from state the pane already holds. */
export function profileCardInput(
    model: BrowserViewModel,
    identity: ProfileCardInput["identity"],
    profile: ProfileCardInput["profile"]
): ProfileCardInput {
    const bypass = model.bypassAtom();
    return {
        identity,
        profile,
        driver: model.driverAgentAtom(),
        tookControl: model.tookControlAtom(),
        takenFrom: model.lastDriverAtom(),
        paused: model.pausedAtom(),
        allowedOrigins: model.allowedOriginsAtom(),
        autoApprove: bypass
            ? { always: !!bypass.always, minutesLeft: model.bypassMinutesLeft(), offSites: model.bypassPaused() }
            : undefined,
        agentName: agentDisplayName,
    };
}

/** The card's lines for a pane in this state. */
export function profileCardRows(i: ProfileCardInput): ProfileCardRows {
    const notes: string[] = [];
    // Auto-approve is the one thing that changes what an agent may do unasked, so it comes first.
    if (i.driver && i.autoApprove) {
        // Off its sites the grant holds nothing: the agent's clicks ask again, as the strip says.
        notes.push(
            i.autoApprove.offSites
                ? tr("browser.profileCard.autoApproveOffSites")
                : tr("browser.profileCard.autoApprove", {
                      left: leftLabel(i.autoApprove.always, i.autoApprove.minutesLeft),
                  })
        );
    }
    if (i.driver && i.allowedOrigins.length > 0) {
        notes.push(tr("browser.driven.limitedTo", { count: i.allowedOrigins.length }));
    }
    return { name: profileName(i), kind: profileKind(i), driver: driverLine(i), notes };
}

/** The card's body, for rows already built. */
export function ProfileCardBody(props: { rows: ProfileCardRows }): JSX.Element {
    return (
        <div class="browser-profile-card" data-testid="browser-profile-card">
            <div class="browser-profile-card-name">{props.rows.name}</div>
            <div class="browser-profile-card-line">{props.rows.kind}</div>
            <div class="browser-profile-card-line browser-profile-card-driver">{props.rows.driver}</div>
            <For each={props.rows.notes}>{(n) => <div class="browser-profile-card-line">{n}</div>}</For>
        </div>
    );
}

/** Focus that came from the keyboard (a click's focus is the person acting, not reading). */
function keyboardFocus(el: EventTarget): boolean {
    if (!(el instanceof HTMLElement)) return false;
    try {
        return el.matches(":focus-visible");
    } catch {
        return true;
    }
}

/**
 * Wraps the Profile button: the card opens the moment the pointer enters (no delay, no fade) and while the button has
 * keyboard focus; it is held shut while the button's menu is open.
 */
export function ProfileHoverCard(props: {
    input: () => ProfileCardInput;
    /** The button's menu is open: no card over it. */
    menuOpen: () => boolean;
    children: JSX.Element;
}): JSX.Element {
    followAgentNames();
    const [focused, setFocused] = createSignal(false);
    const rows = () => profileCardRows(props.input());
    return (
        <Tooltip
            immediate
            passive
            placement="bottom"
            disable={props.menuOpen()}
            forceOpen={focused() && !props.menuOpen()}
            divClassName="ui-tooltip-anchor"
            content={<ProfileCardBody rows={rows()} />}
        >
            <span
                class="browser-profile-card-focus"
                onFocusIn={(e) => setFocused(keyboardFocus(e.target))}
                onFocusOut={() => setFocused(false)}
            >
                {props.children}
            </span>
        </Tooltip>
    );
}
