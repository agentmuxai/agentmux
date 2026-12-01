// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
/*
 * The page's typing and census lines, read back into numbers (formats in frontend/perf/typing-probe.ts and
 * frontend/perf/census.ts), and what a run adds up to. Pure: no files, no printing (perf-report.mjs does those).
 */

const TYPING =
    /\[perf\] typing key-to-paint window=(\d+)s surface=(\S+) keys=(\d+) median=(\d+)ms p95=(\d+)ms p99=(\d+)ms worst=(\d+)ms stalls100=(\d+) stalls250=(\d+)(?: causes=(\S+))?/;
const CENSUS = /\[perf\] census window=(\d+)s keys=(\d+) panes=(\d+)(?: mut-sample=\d+s keys-in-sample=(\d+))?: (.*)$/;
const CENSUS_ROW = /^(SUSPECT )?(\S+) (.+) (\d+) \((-|[\d.]+)\/key\)$/;

/** One typing window's line as numbers, or null. */
export function parseTyping(line) {
    const m = TYPING.exec(line);
    if (!m) return null;
    const causes = {};
    for (const part of (m[10] ?? "").split(",")) {
        const [name, n] = part.split(":");
        if (name && n) causes[name] = Number(n);
    }
    return {
        surface: m[2],
        keys: Number(m[3]),
        median: Number(m[4]),
        p95: Number(m[5]),
        p99: Number(m[6]),
        worst: Number(m[7]),
        stalls100: Number(m[8]),
        stalls250: Number(m[9]),
        causes,
    };
}

/** One census window's line as `{ keys, sampledKeys, panes, rows: [{ group, name, n, suspect }] }`, or null. */
export function parseCensus(line) {
    const m = CENSUS.exec(line);
    if (!m) return null;
    const rows = [];
    for (const part of m[5].split(" | ")) {
        const r = CENSUS_ROW.exec(part.trim());
        if (r) rows.push({ group: r[2], name: r[3], n: Number(r[4]), suspect: Boolean(r[1]) });
    }
    return { keys: Number(m[2]), panes: Number(m[3]), sampledKeys: Number(m[4] ?? 0), rows };
}

/** A new, empty run. */
export function newRun() {
    return { typing: new Map(), census: new Map(), censusWindows: 0 };
}

/** Add a typing window to a run, under its surface. */
export function addTyping(run, w) {
    const s = run.typing.get(w.surface) ?? { windows: 0, keys: 0, stalls100: 0, stalls250: 0, worst: 0, worstP99: 0, med: 0, p95: 0, p99: 0, causes: {} };
    s.windows++;
    s.keys += w.keys;
    s.stalls100 += w.stalls100;
    s.stalls250 += w.stalls250;
    s.worst = Math.max(s.worst, w.worst);
    s.worstP99 = Math.max(s.worstP99, w.p99);
    // Percentiles of separate windows cannot be merged exactly: they are averaged by the keys each window held.
    s.med += w.median * w.keys;
    s.p95 += w.p95 * w.keys;
    s.p99 += w.p99 * w.keys;
    for (const [c, n] of Object.entries(w.causes)) s.causes[c] = (s.causes[c] ?? 0) + n;
    run.typing.set(w.surface, s);
}

/** Add a census window to a run: counts add up, and each row remembers the keys of the windows it was listed in. */
export function addCensus(run, w) {
    run.censusWindows++;
    for (const r of w.rows) {
        const id = `${r.group} ${r.name}`;
        const row = run.census.get(id) ?? { group: r.group, name: r.name, n: 0, keys: 0, panes: 0, windows: 0, suspect: false };
        row.n += r.n;
        row.keys += r.group === "mut" ? w.sampledKeys : w.keys;
        row.panes += w.panes;
        row.windows++;
        row.suspect = row.suspect || r.suspect;
        run.census.set(id, row);
    }
}

/** A surface's totals as plain numbers: weighted percentiles, and stalls per 1000 keys. */
export function typingTotals(s) {
    const per = (v) => (s.keys > 0 ? Math.round(v / s.keys) : 0);
    return {
        windows: s.windows,
        keys: s.keys,
        median: per(s.med),
        p95: per(s.p95),
        p99: per(s.p99),
        worstP99: s.worstP99,
        worst: s.worst,
        stalls100: s.stalls100,
        stalls250: s.stalls250,
        stalls250Per1000: s.keys > 0 ? Math.round((1000 * s.stalls250) / s.keys) : 0,
        causes: s.causes,
    };
}

/** The census rows by count per key, the top `n`; a row is a suspect when the page marked it, or it ran more than once per key per pane. */
export function censusTop(run, n = 10) {
    return [...run.census.values()]
        .map((r) => {
            const perKey = r.keys > 0 ? r.n / r.keys : 0;
            const panes = Math.max(1, r.panes / r.windows);
            return { group: r.group, name: r.name, n: r.n, perKey, windows: r.windows, suspect: r.suspect || perKey / panes > 1 };
        })
        .sort((a, b) => b.perKey - a.perKey)
        .slice(0, n);
}

/** One stall record (the flight recorder's dump around a stall) as `{ reason, side, host, worstKey }`, or null. */
export function parseStallRecord(line) {
    const at = line.indexOf("[perf] stall-record ");
    if (at < 0) return null;
    let rec;
    try {
        rec = JSON.parse(line.slice(at + "[perf] stall-record ".length));
    } catch {
        return null;
    }
    if (!rec || typeof rec !== "object") return null;
    return {
        reason: typeof rec.reason === "string" ? rec.reason : "unknown",
        side: typeof rec.side === "string" ? rec.side : "unknown",
        host: rec.host && typeof rec.host === "object" ? rec.host : null,
        worstKey: Number(rec.keys?.worst ?? 0),
    };
}

/** Add a stall record to a run: how many, by side and by what raised it, and the highest host load seen around one. */
export function addStall(run, rec) {
    const s = (run.stalls ??= { n: 0, bySide: {}, byReason: {}, hostPeak: 0, srvPeak: 0, cefPeak: 0, withHost: 0 });
    s.n++;
    s.bySide[rec.side] = (s.bySide[rec.side] ?? 0) + 1;
    s.byReason[rec.reason] = (s.byReason[rec.reason] ?? 0) + 1;
    if (rec.host) {
        s.withHost++;
        s.hostPeak = Math.max(s.hostPeak, Number(rec.host.peak ?? 0));
        s.srvPeak = Math.max(s.srvPeak, Number(rec.host.srvPeak ?? 0));
        s.cefPeak = Math.max(s.cefPeak, Number(rec.host.cefPeak ?? 0));
    }
}
