// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Clean-up of the repository's GitHub Actions caches, run daily by .github/workflows/actions-cache-cleanup.yml.
//
// The repository's caches are limited to 10 GB and GitHub evicts the least recently used ones when they pass it. A cache that a
// pull request run saves belongs to that pull request alone (no other ref can read it), yet each is a gigabyte, so a few days of
// pull requests push out the nightly's warm macOS cache, which takes hours to rebuild. This removes what nobody will read again:
//   - caches of a pull request that is closed or merged;
//   - caches of a pull request or a merge queue group not used for three days (a queue group's ref is one-shot: two hours);
//   - caches of any other ref (main, tags) not used for eight days;
//   - on one ref, a cache superseded by a newer one of the same family (the same key but for its last eight hex digits, which
//     follow the lockfile and the manifests: a release changes them, and every push after one saves a new copy) once it is
//     an hour idle (a lockfile change saves a second copy of main's caches, and until the old one goes the pair pushes the
//     repository past 10 GB, where GitHub evicts the nightly's cache);
//   - then, if the caches still pass the budget (8 GB, under GitHub's 10 GB cap), the least recently used, until they fit.
//     GitHub evicts the least recently used at 10 GB, and that is the nightly's macOS cache, read once a day while main's
//     caches are read on every push; the budget keeps room so that GitHub never has to.
// It never removes a nightly build-and-test key (the macOS legs' caches), whatever its age.
//
// Usage: node scripts/actions-cache-cleanup.mjs [--dry-run]   (GH_TOKEN and GITHUB_REPOSITORY in the environment)

const DAY = 24 * 60 * 60 * 1000;
const HOUR = 60 * 60 * 1000;
/** What the caches may total after a clean-up: under GitHub's 10 GB cap, with room for what one day's runs save. */
export const BUDGET = 8e9;

/** A merge queue group's ref is used by one run and never again: its caches go once they are this idle. */
const QUEUE_IDLE = 2 * HOUR;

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
            if (idle > QUEUE_IDLE) out.push({ cache, why: "a merge queue group's, unused for 2 hours" });
        } else if (idle > 8 * DAY) {
            out.push({ cache, why: "unused for 8 days" });
        }
    }
    // Superseded: one ref, one family, a newer cache exists.
    const gone = new Set(out.map((d) => d.cache.id));
    const newest = new Map();
    for (const cache of caches) {
        const slot = `${cache.ref} ${cache.key.replace(/-[0-9a-f]{8}$/, "")}`;
        const best = newest.get(slot);
        if (!best || Date.parse(cache.created_at) > Date.parse(best.created_at)) newest.set(slot, cache);
    }
    for (const cache of caches) {
        if (isNightlyKey(cache.key) || gone.has(cache.id)) continue;
        const slot = `${cache.ref} ${cache.key.replace(/-[0-9a-f]{8}$/, "")}`;
        if (newest.get(slot) !== cache && now - Date.parse(cache.last_accessed_at) > HOUR) {
            out.push({ cache, why: "superseded by a newer cache of the same family" });
            gone.add(cache.id);
        }
    }
    // Over the budget: the least recently used first, never a nightly key.
    let total = caches.filter((c) => !gone.has(c.id)).reduce((n, c) => n + c.size_in_bytes, 0);
    const lru = caches
        .filter((c) => !gone.has(c.id) && !isNightlyKey(c.key))
        .sort((a, b) => Date.parse(a.last_accessed_at) - Date.parse(b.last_accessed_at));
    for (const cache of lru) {
        if (total <= BUDGET) break;
        out.push({ cache, why: "over the 8 GB budget, least recently used" });
        total -= cache.size_in_bytes;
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
    if (total(left) > BUDGET) console.log(`::warning::the caches still total more than ${gb(BUDGET)} GB after the clean-up (the nightly's keys are never removed): GitHub evicts the least recently used past 10 GB`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
    main().catch((e) => {
        console.error(e);
        process.exit(1);
    });
}
