// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getMuxObjectAtom } from "@/store/mos";
import type { ReadObject } from "./floater-chips";

/**
 * The shared objects as this window holds them: a read tracked by whatever computation makes it. Through `getMuxObjectAtom`,
 * not `getObjectValue`: a floater's objects are held by nobody in this window, and only the atom pins the cache entry for the
 * reading computation's lifetime, so an update to the floater's selected tab still reaches it after the entry's hold time.
 */
export const readObject = ((oref: string) => getMuxObjectAtom<MuxObj>(oref)() ?? undefined) as ReadObject;
