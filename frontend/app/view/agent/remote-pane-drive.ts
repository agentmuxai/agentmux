// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Driving a remote pane: what a person types in it goes to the agent on the other computer, as them
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md, §4 and §6).
 *
 * A remote pane opens watching, whatever the host allowed: driving is the person's own click on "Drive", and one
 * click goes back to watching. The host's grant (`Hello.send`, in the open answer) says only what to offer; the host
 * decides each send again, and says why when it refuses, in this computer's words (`Refusal::send_text`).
 */

import { createSignal, type Accessor } from "solid-js";
import type { RemoteTarget } from "@/app/store/remote-pane-guard";
import type { RemotePaneSendResult } from "@/types/rpc/RemotePaneSendResult";

/** Whether the host lets this computer drive: `unknown` until it has answered, or when it says something else. */
export type DriveGrant = "unknown" | "allowed" | "off";

/** What a remote pane's drive control reads and does. */
export interface RemoteDrive {
    readonly grant: Accessor<DriveGrant>;
    readonly driving: Accessor<boolean>;
    readonly sending: Accessor<boolean>;
    /** Why the last send was not taken, in this computer's words; empty after a send that was. */
    readonly error: Accessor<string>;
    /** A person's click: start driving. Nothing happens when the host has not allowed it. */
    start(): void;
    /** One click back to watching. */
    stop(): void;
    /** Sends `text` as the person. True when the host took it; false leaves the text with the person, with `error` set. */
    send(text: string): Promise<boolean>;
    /** The host's hello said whether this computer may send: `allowed`, `off`, or something else (unknown). */
    learn(send: string): void;
    /** The same from the open answer, which is older than any grant heard as a change while it was pending. */
    learnFromOpen(send: string): void;
}

/** What the pane sends through, so a test can stand in for srv. */
export interface RemoteDriveRpc {
    send(target: RemoteTarget, message: string, messageId: string): Promise<RemotePaneSendResult>;
}

/** A fresh id for a message: the host takes a repeat of one id once. */
function newMessageId(): string {
    return crypto.randomUUID();
}

/** The drive state of the pane showing `target`. */
export function createRemoteDrive(target: RemoteTarget, rpc: RemoteDriveRpc): RemoteDrive {
    const [grant, setGrant] = createSignal<DriveGrant>("unknown");
    const [driving, setDriving] = createSignal(false);
    const [sending, setSending] = createSignal(false);
    const [error, setError] = createSignal("");
    // The text that last failed and its id: sent again as it was, the host takes it once even if the first reached it.
    let retry: { text: string; id: string } | null = null;
    let heard = false;
    const learn = (send: string) => {
        setGrant(send === "allowed" ? "allowed" : send === "off" ? "off" : "unknown");
        if (send === "off") setDriving(false);
    };
    return {
        grant,
        driving,
        sending,
        error,
        start() {
            if (grant() === "off") return;
            setError("");
            setDriving(true);
        },
        stop() {
            setDriving(false);
            setError("");
        },
        async send(text) {
            if (sending() || !driving() || !text.trim()) return false;
            const id = retry && retry.text === text ? retry.id : newMessageId();
            setSending(true);
            setError("");
            try {
                await rpc.send(target, text, id);
                retry = null;
                return true;
            } catch (err) {
                retry = { text, id };
                setError(err instanceof Error ? err.message : String(err));
                return false;
            } finally {
                setSending(false);
            }
        },
        learn(send) {
            heard = true;
            learn(send);
        },
        learnFromOpen(send) {
            if (!heard) learn(send);
        },
    };
}
