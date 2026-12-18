// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shared cache for object URLs made from a made-on-demand blob: one job per key, bounded concurrency,
 * abort when every caller that asked has gone, a failed key not retried, and an LRU cap on entries.
 */

interface Job {
    promise: Promise<string | null>;
    controller: AbortController;
    interest: number;
}

export type ObjectUrlMaker = (signal: AbortSignal) => Promise<Blob | null>;

export function createObjectUrlCache(options: { maxCached: number; maxActive: number; blocked?: () => boolean }) {
    const cache = new Map<string, string>();
    const inflight = new Map<string, Job>();
    const failed = new Set<string>();
    let active = 0;
    const waiting: (() => void)[] = [];

    const slot = async <T>(work: () => Promise<T>): Promise<T> => {
        if (active >= options.maxActive) await new Promise<void>((r) => waiting.push(r));
        else active++;
        try {
            return await work();
        } finally {
            const next = waiting.shift();
            if (next) next();
            else active--;
        }
    };

    /** A cached URL, touching its LRU position, without making one. */
    const cached = (key: string): string | undefined => {
        const url = cache.get(key);
        if (url) {
            cache.delete(key);
            cache.set(key, url);
        }
        return url;
    };

    const make = (key: string, maker: ObjectUrlMaker, signal: AbortSignal): Promise<string | null> =>
        slot(async () => {
            if (signal.aborted) return null;
            try {
                const blob = await maker(signal);
                if (!blob || signal.aborted) return null;
                const url = URL.createObjectURL(blob);
                cache.set(key, url);
                while (cache.size > options.maxCached) {
                    const [oldKey, oldUrl] = cache.entries().next().value!;
                    cache.delete(oldKey);
                    URL.revokeObjectURL(oldUrl);
                }
                return url;
            } catch {
                if (!signal.aborted) failed.add(key);
                return null;
            } finally {
                if (inflight.get(key)?.controller.signal === signal) inflight.delete(key);
            }
        });

    const load = (key: string, maker: ObjectUrlMaker, signal?: AbortSignal): Promise<string | null> => {
        const hit = cached(key);
        if (hit) return Promise.resolve(hit);
        if (options.blocked?.() || failed.has(key)) return Promise.resolve(null);
        let job = inflight.get(key);
        if (!job) {
            const controller = new AbortController();
            job = { controller, interest: 0, promise: make(key, maker, controller.signal) };
            inflight.set(key, job);
        }
        const j = job;
        j.interest++;
        signal?.addEventListener(
            "abort",
            () => {
                if (--j.interest <= 0 && inflight.get(key) === j) {
                    inflight.delete(key);
                    j.controller.abort();
                }
            },
            { once: true }
        );
        return j.promise;
    };

    const reset = (): void => {
        for (const url of cache.values()) URL.revokeObjectURL(url);
        cache.clear();
        inflight.clear();
        failed.clear();
        active = 0;
        waiting.length = 0;
    };

    return { cached, load, reset };
}
