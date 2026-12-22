// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the agent pane's sign-in panel hands the key box: the saved key to offer, and what saving or choosing one does. */

import { getBlockMetaKeyAtom } from "@/app/store/global";
import { createResource, type Accessor } from "solid-js";
import { saveKey, savedKeyFor, useSavedKey } from "../flows/login-key";
import type { LoginSubject } from "../flows/login-subject";
import type { LoginKeyEntryProps } from "./InAppLoginKeyEntry";

const NO_KEY: Omit<LoginKeyEntryProps, "subject"> = {
    onSave: async () => null,
    onUseSaved: async () => null,
};

export function createLoginKeyEntry(
    subject: Accessor<LoginSubject | null>,
    blockId: Accessor<string | undefined>,
    agentName: Accessor<string | undefined>,
    onChosen: () => void,
): Accessor<Omit<LoginKeyEntryProps, "subject"> | undefined> {
    const [saved] = createResource(
        () => subject()?.apiKeyService,
        (service) => savedKeyFor(service).catch(() => null),
    );
    const agentId = (): string | undefined => {
        const id = blockId();
        return id ? (getBlockMetaKeyAtom(id, "agentId")() as string | undefined) : undefined;
    };
    return () => {
        const service = subject()?.apiKeyService;
        // A provider that takes no key still gets the entry, so its "signs in through X only" line shows.
        if (!service) return subject() ? NO_KEY : undefined;
        const agent = agentId();
        if (!agent) return undefined;
        return {
            savedKeyName: saved()?.name,
            onSave: async (key) => {
                const done = await saveKey(agent, agentName() || "agent", service, key);
                if (done.error) return done.error;
                onChosen();
                return null;
            },
            onUseSaved: async () => {
                const found = saved();
                if (!found) return null;
                try {
                    await useSavedKey(agent, service, found.accountId);
                } catch (err) {
                    return (err as Error)?.message ?? String(err);
                }
                onChosen();
                return null;
            },
        };
    };
}
