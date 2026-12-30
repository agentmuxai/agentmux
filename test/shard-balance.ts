// How the frontend tests are dealt to CI's shards. vitest's default slices them by a hash of the path, which in one run
// put 324 s of test time on one shard and 206 s on another. vitest.config.ts uses this for `--shard`.

/** Files whose tests take 5 s or more, in seconds (measured in CI, 2026-12-30). A stale or missing entry only makes
 * the shards less even: every file is still dealt. */
export const SLOW_FILES: Record<string, number> = {
    "frontend/app/view/editor/editor-view.session.test.tsx": 91,
    "frontend/app/view/agent/components/AgentComposerStrip.figures.test.tsx": 58,
    "frontend/app/element/ui/text-drag.layout.test.ts": 48,
    "frontend/app/view/agent/components/AgentComposerStrip.layout.test.tsx": 21,
    "frontend/app/view/agent/virtualization/AgentDocumentVirtualList.older-page.test.tsx": 21,
    "frontend/app/element/ui/pane-select.layout.test.ts": 16,
    "frontend/app/view/connectors/connectors-google.test.tsx": 14,
    "frontend/app-init.host-mux.test.ts": 12,
    "frontend/app/view/agent/components/layout-browser.test.ts": 12,
    "frontend/app/view/atlas/atlas-node-icon.layout.test.tsx": 11,
    "frontend/app/view/browser/use-pane-rect-sync.hibernate.test.tsx": 11,
    "frontend/app/modals/command-palette.layout.test.ts": 10,
    "frontend/app/view/vault/vault-qr-scan.test.ts": 9,
    "scripts/perf/type-into-pane.test.mjs": 9,
    "frontend/app/view/editor/editor-unsaved-text.test.ts": 9,
    "frontend/app/view/toolchain/toolchain-view.paths.test.tsx": 8,
    "scripts/perf/memory-lab/memory-lab.test.mjs": 8,
    "frontend/app/window/more-dropdown.crossing.test.tsx": 8,
    "frontend/app/view/settings/sections/keyboard-recorder.test.tsx": 7,
    "frontend/app/view/accounts/AgentMuxConnectPanel.test.ts": 7,
    "frontend/app/view/agent/components/PeekOverlay.wheel-keep.layout.test.ts": 7,
    "frontend/app/view/files/files-view.test.tsx": 6,
    "frontend/app/view/agent/attachments/attachment-tray-state.test.ts": 6,
    "frontend/app/view/editor/editor-view.panels.test.tsx": 6,
    "frontend/app/view/settings/settings-columns.layout.test.ts": 6,
};

/** A file's cost: its tests, plus its environment, imports and transforms (jsdom's environment is the large one). */
export function weightOf(path: string, project: string): number {
    const jsdom = project === "jsdom";
    return (jsdom ? 1.05 : 0.2) + (SLOW_FILES[path] ?? (jsdom ? 0.45 : 0.15));
}

/** What ci-pr.yml gives a shard besides vitest, in the same unit, when there are four: shard 1 checks the types and
 * the generated files, shard 2 builds the frontend. */
const EXTRA_STEPS: Record<number, number[]> = { 4: [60, 35, 0, 0] };

/** Deal `items` into `count` shards, heaviest first into the lightest. Every item lands in exactly one, and the
 * result doesn't depend on the order they arrive in: each shard's job computes this for itself. */
export function dealShards<T>(
    items: readonly T[],
    count: number,
    keyOf: (item: T) => string,
    weight: (item: T) => number
): T[][] {
    const shards: T[][] = Array.from({ length: count }, () => []);
    const load = [...(EXTRA_STEPS[count] ?? new Array<number>(count).fill(0))];
    const order = [...items].sort((a, b) => weight(b) - weight(a) || (keyOf(a) < keyOf(b) ? -1 : 1));
    for (const item of order) {
        const lightest = load.indexOf(Math.min(...load));
        shards[lightest].push(item);
        load[lightest] += weight(item);
    }
    return shards;
}
