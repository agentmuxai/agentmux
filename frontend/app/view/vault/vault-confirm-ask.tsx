// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Reveal card asks when the system has no prompt of its own (Linux): which panel, for which part and use
// (docs/specs/SPEC_VAULT_LINUX_CONFIRM_ITS_YOU_AND_PROTECTED_STORAGE_2026_12_05.md §3.1).

import { createSignal, onMount, type Accessor, type JSX } from "solid-js";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { VaultConfirmPanel } from "./vault-confirm-panel";
import { answerConfirm, confirmStatus, type ConfirmStart, type ConfirmUse } from "./vault-store";

/** The panel that asks inside the card: which part and use it is for, and what it asks. */
export interface Asking {
    part: string;
    use: ConfirmUse;
    /** The login password (checked by the system), or the Vault passphrase. */
    way: "password" | "passphrase";
    /** No passphrase exists yet: the panel is for choosing one. */
    setting: boolean;
    waitSecs: number;
    /** With the login password: a Vault passphrase exists to offer instead. */
    canSwitch: boolean;
}

/** How the panel is to ask, from what the host said when a confirmation began. */
export type HowAsked = Pick<Asking, "way" | "setting" | "waitSecs" | "canSwitch">;

export function howAsked(begun: ConfirmStart): HowAsked {
    const password = begun.way === "password";
    return { way: password ? "password" : "passphrase", setting: !password && begun.set === false, waitSecs: begun.wait_secs ?? 0, canSwitch: begun.passphrase_set === true };
}

/** The panel to open for what the host said when a Reveal or Copy began. */
export function askingFrom(part: string, use: ConfirmUse, begun: ConfirmStart): Asking {
    return { part, use, ...howAsked(begun) };
}

/** Which way confirms the person here, once the host has said; null before that. */
export function useConfirmWay(): Accessor<string | null> {
    const [way, setWay] = createSignal<string | null>(null);
    onMount(() => void confirmStatus().then((s) => setWay(s?.way ?? null)).catch(() => {}));
    return way;
}

/** The panel that asks inside the card, for the part and use that were pressed. */
export function AskPanel(props: {
    entry: VaultEntryInfo;
    parts: { name: string; label: string }[];
    asking: Asking;
    onConfirmed: () => void;
    onCancel: () => void;
    /** The login password is paused or the system gave no answer: ask the Vault passphrase instead. */
    onSwitch: () => void;
}): JSX.Element {
    const a = props.asking;
    return (
        <VaultConfirmPanel
            way={a.way}
            what={`${props.entry.label} (${props.parts.find((p) => p.name === a.part)?.label ?? a.part})`}
            use={a.use}
            setting={a.setting}
            waitSecs={a.waitSecs}
            answer={(passphrase, repeat) => answerConfirm(props.entry.id, a.part, a.use, a.way, passphrase, repeat)}
            onConfirmed={props.onConfirmed}
            onCancel={props.onCancel}
            onUsePassphrase={a.canSwitch ? props.onSwitch : undefined}
            onUnavailable={props.onSwitch}
        />
    );
}
