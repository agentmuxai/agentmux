// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { BrowserBookmark } from "@/types/rpc/BrowserBookmark";

// The bookmark lookup, extracted out of browser-nav-bar.tsx so it is directly
// unit-testable without rendering the Solid component. See
// docs/specs/SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md.

/** Exact-URL lookup — bookmarks are deduped by URL, not by id. */
export function findBookmark(list: BrowserBookmark[], url: string): BrowserBookmark | undefined {
    return list.find((b) => b.url === url);
}
