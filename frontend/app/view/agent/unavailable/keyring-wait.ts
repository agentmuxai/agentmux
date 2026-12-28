// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * keyring-wait — a pane whose agent can't start because the system keyring is locked (Linux).
 *
 * srv seals the pane's environment with a key it keeps in the keyring. While it can't read that key, the window gets
 * the values as stored and srv refuses the start. So the pane does not try: it says the keyring is locked, offers
 * Unlock, and after the unlock reads its block again and loads anew. That also reads its history again, which srv
 * can only attribute with the key.
 */

import { createSignal } from "solid-js";

import { getBlockMetaKeyAtom } from "@/app/store/global";
import * as MOS from "@/app/store/mos";
import { loadVaultKeyring } from "@/app/view/vault/vault-store";

/** The start of a value srv could not open (`block_env_seal.rs`). */
const SEALED = "agentmux-sealed-block-env:";
/** How often a waiting pane looks at the keyring. Looking opens no dialog. */
const LOOK_AGAIN_MS = 3000;
/** After an unlock made by another program srv takes its key up only at its next look, up to 15 s later. So the block
 *  is read again until its values open, for this long with the keyring open. */
const OPEN_WAIT_MS = 20_000;
const REREAD_MS = 500;

/** Whether `cmd:env`, an object or its JSON text, holds a value srv could not open. */
export function envIsSealed(env: unknown): boolean {
    let map = env;
    if (typeof map === "string") {
        try {
            map = JSON.parse(map);
        } catch {
            return false;
        }
    }
    if (!map || typeof map !== "object") return false;
    return Object.values(map).some((v) => typeof v === "string" && v.startsWith(SEALED));
}

const [waiting, setWaiting] = createSignal<ReadonlySet<string>>(new Set());

const [loads, setLoads] = createSignal<ReadonlyMap<string, number>>(new Map());

/** Which load of its view pane `blockId` is on, from 1 (reactive). The view is keyed on it. */
export function paneLoad(blockId: string): number {
    return loads().get(blockId) ?? 1;
}

/** Pane `blockId` is waiting for the keyring to be unlocked before it starts its agent (reactive). */
export function waitsForKeyring(blockId: string): boolean {
    return waiting().has(blockId);
}

function markWaiting(blockId: string, on: boolean): void {
    setWaiting((prev) => {
        if (prev.has(blockId) === on) return prev;
        const next = new Set(prev);
        if (on) next.add(blockId);
        else next.delete(blockId);
        return next;
    });
}

const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export interface KeyringGate {
    /** Runs `start` at once. While the keyring that holds the pane's environment is locked it waits instead, and after
     *  the unlock the pane is loaded anew, which starts it. */
    start: (start: () => Promise<void>) => Promise<void>;
    dispose: () => void;
}

export function createKeyringGate(blockId: string): KeyringGate {
    let gone = false;
    let waitingNow = false;
    const sealed = () => envIsSealed(getBlockMetaKeyAtom(blockId, "cmd:env")());
    let canLock = true;
    /** A look that fails says nothing, so `otherwise` stands. */
    const locked = (otherwise: boolean) =>
        loadVaultKeyring().then(
            (s) => {
                canLock = s.can_lock !== false;
                return s.keyring_locked;
            },
            () => otherwise
        );

    /** True when the keyring was found locked, so the pane was loaded without its key. */
    async function untilItOpens(): Promise<boolean> {
        const oref = MOS.makeORef("block", blockId);
        let waited = false;
        let openFor = 0;
        let isLocked = await locked(false);
        while (!gone) {
            if (isLocked) {
                waited = true;
                openFor = 0;
                markWaiting(blockId, true);
                await pause(LOOK_AGAIN_MS);
            } else {
                // Opening a value changes nothing stored, so the block comes back at the version already cached.
                await MOS.reloadMuxObject(oref, { sameVersion: true }).catch(() => {});
                // Still sealed after all that time, or with no keyring that locks (macOS, Windows, a file store): the key
                // is not the one, and the start says so.
                if (!sealed() || !canLock || openFor >= OPEN_WAIT_MS) break;
                await pause(REREAD_MS);
                openFor += REREAD_MS;
            }
            isLocked = await locked(isLocked);
        }
        return waited;
    }

    return {
        async start(start) {
            if (!sealed()) return start();
            // Asked again while waiting: the one start follows the unlock.
            if (waitingNow) return;
            waitingNow = true;
            let waited = false;
            try {
                waited = await untilItOpens();
            } finally {
                waitingNow = false;
                markWaiting(blockId, false);
            }
            if (gone) return;
            // Loading anew would only repeat the wait for values that stayed sealed.
            if (waited && !sealed()) setLoads((prev) => new Map(prev).set(blockId, paneLoad(blockId) + 1));
            else await start();
        },
        dispose() {
            gone = true;
            markWaiting(blockId, false);
        },
    };
}
