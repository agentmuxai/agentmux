// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The typed address of the account an agent is on: whether one can be typed (the account reports none), and the
 * composer strip's panel for it.
 */

import { createEffect, createMemo, createSignal, on, type Accessor } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { accountAddress, type Account } from "@/app/view/identity/identity-model";

import type { AddressControl } from "../components/typed-address";

export function useAddressControl(accounts: Accessor<readonly Account[]>, linkedId: Accessor<string | undefined>): Accessor<AddressControl | undefined> {
    const [open, setOpen] = createSignal(false);
    // A panel opened for one account never saves to the next.
    createEffect(on(linkedId, () => setOpen(false)));
    return createMemo((): AddressControl | undefined => {
        const account = accounts().find((a) => a.id === linkedId());
        // Only a browser sign-in takes a typed address: a key goes by its name.
        if (account?.kind !== "oauth") return undefined;
        const address = accountAddress(account);
        if (address && !address.typed) return undefined;
        const id = account.id;
        return {
            missing: !address,
            value: address?.email ?? "",
            by: address ? address.by : undefined,
            open: open(),
            openPanel: () => setOpen(true),
            close: () => setOpen(false),
            save: (email) => RpcApi.IdentityAccountSetAddressCommand(TabRpcClient, { account_id: id, email }),
        };
    });
}
