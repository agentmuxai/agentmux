// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Clean-up of the repository's GitHub Actions caches, run daily by .github/workflows/actions-cache-cleanup.yml.
//
// The repository's caches are limited to 10 GB and GitHub evicts the least recently used ones when they pass it. A cache that a
// pull request run saves belongs to that pull request alone (no other ref can read it), yet each is a gigabyte, so a few days of
// pull requests push out the nightly's warm macOS cache, which takes hours to rebuild. This removes what nobody will read again:
//   - caches of a pull request that is closed or merged;
//   - caches of a pull request or a merge queue group not used for three days (a queue group's ref is one-shot: one day);
//   - caches of any other ref (main, tags) not used for eight days.
// It never removes a nightly build-and-test key (the macOS legs' caches), whatever its age.
//
// Usage: node scripts/actions-cache-cleanup.mjs [--dry-run]   (GH_TOKEN and GITHUB_REPOSITORY in the environment)

const DAY = 24 * 60 * 60 * 1000;

/** The nightly's build-and-test caches: never removed here. */
export function isNightlyKey(key) {
    return key.includes("-build-and-test-");
}

/**
 * Decide what to remove. `caches`: the API's actions_caches; `pullState(n)`: "open" or "closed" for pull request n;
 * `now`: ms. Returns [{ cache, why }].
 */
export function choose(caches, pullState, now) {
    const out = [];
    for (const cache of caches) {
        if (isNightlyKey(cache.key)) continue;
        const idle = now - Date.parse(cache.last_accessed_at);
        const pull = /^refs\/pull\/(\d+)\//.exec(cache.ref);
        if (pull) {
            if (pullState(Number(pull[1])) !== "open") out.push({ cache, why: "its pull request is closed" });
            else if (idle > 3 * DAY) out.push({ cache, why: "unused for 3 days" });
        } else if (cache.ref.startsWith("refs/heads/gh-readonly-queue/")) {
            if (idle > DAY) out.push({ cache, why: "a merge queue group's, unused for a day" });
        } else if (idle > 8 * DAY) {
            out.push({ cache, why: "unused for 8 days" });
        }
    }
    return out;
}

const gb = (bytes) => (bytes / 1e9).toFixed(2);

async function main() {
    const dryRun = process.argv.includes("--dry-run");
    const repo = process.env.GITHUB_REPOSITORY;
    const token = process.env.GH_TOKEN;
    if (!repo || !token) throw new Error("GITHUB_REPOSITORY and GH_TOKEN are required");
    const api = async (path, init = {}) => {
        const res = await fetch(`https://api.github.com/repos/${repo}${path}`, {
            ...init,
            headers: { authorization: `Bearer ${token}`, accept: "application/vnd.github+json", "x-github-api-version": "2022-11-28" },
        });
        if (!res.ok && !(init.method === "DELETE" && res.status === 404)) throw new Error(`${init.method ?? "GET"} ${path}: ${res.status}`);
        return init.method === "DELETE" ? null : res.json();
    };

    const caches = [];
    for (let page = 1; ; page++) {
        const body = await api(`/actions/caches?per_page=100&page=${page}`);
        caches.push(...body.actions_caches);
        if (body.actions_caches.length < 100) break;
    }
    const total = (list) => list.reduce((n, c) => n + c.size_in_bytes, 0);
    console.log(`before: ${caches.length} caches, ${gb(total(caches))} GB`);

    // A pull request's state, asked once for each.
    const states = new Map();
    for (const c of caches) {
        const m = /^refs\/pull\/(\d+)\//.exec(c.ref);
        if (m && !states.has(Number(m[1]))) states.set(Number(m[1]), (await api(`/pulls/${m[1]}`)).state);
    }
    const doomed = choose(caches, (n) => states.get(n) ?? "open", Date.now());
    for (const { cache, why } of doomed) {
        console.log(`${dryRun ? "would remove" : "remove"} ${cache.id} ${(cache.size_in_bytes / 1e6).toFixed(0)} MB ${cache.ref} ${cache.key.slice(0, 60)}: ${why}`);
        if (!dryRun) await api(`/actions/caches/${cache.id}`, { method: "DELETE" });
    }
    const left = caches.filter((c) => !doomed.some((d) => d.cache.id === c.id));
    console.log(`after${dryRun ? " (dry run)" : ""}: ${left.length} caches, ${gb(total(left))} GB; removed ${doomed.length}, ${gb(total(doomed.map((d) => d.cache)))} GB`);
    if (total(left) > 9e9) console.log("::warning::the caches still total more than 9 GB after the clean-up: GitHub will evict the least recently used");
}

if (import.meta.url === `file://${process.argv[1]}`) {
    main().catch((e) => {
        console.error(e);
        process.exit(1);
    });
}
