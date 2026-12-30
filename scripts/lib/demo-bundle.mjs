// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The landing demo bundle's build contract: base /demo/, noindex + CSP in the page head, no
// source maps, and the unused PDF/font assets pruned. The build script and its tests share these.

import fs from "node:fs";
import path from "node:path";

export const DEMO_BASE = "/demo/";
export const DEMO_ROBOTS_META = '<meta name="robots" content="noindex">';
export const DEMO_COMMAND_LIMIT = 150;

/** What a finished seed-mode tour must satisfy; an empty list means the tour passed. */
export function demoTourProblems(tour) {
    const problems = [];
    if (!tour || tour.marker !== "booted") problems.push(`tour did not boot (marker ${tour?.marker ?? "missing"})`);
    for (const error of tour?.errors ?? []) problems.push(`console/page error: ${error}`);
    if (typeof tour?.distinct !== "number" || tour.distinct > DEMO_COMMAND_LIMIT) {
        problems.push(`distinct commands ${tour?.distinct ?? "missing"} exceed the limit ${DEMO_COMMAND_LIMIT}`);
    }
    if (!String(tour?.banner ?? "").includes("DEMO DATA")) problems.push("DEMO DATA banner is missing");
    for (const view of tour?.views ?? []) {
        if (!view.opened) problems.push(`view did not open: ${view.label}`);
    }
    const interactions = tour?.interactions;
    if (!interactions || (interactions.questionOptions?.length ?? 0) < 3) {
        problems.push("the tests-agent question did not offer three options");
    }
    if (!interactions?.answered) problems.push("the tests-agent question was not answered");
    if (!interactions?.cardMoved) problems.push("the named Kanban card did not move");
    return problems;
}

/** The CSP meta the demo page carries: every resource local, and no network connection possible. */
export function demoContentSecurityPolicy() {
    return [
        "default-src 'self'",
        "script-src 'self'",
        "style-src 'self' 'unsafe-inline'",
        "img-src 'self' data: blob:",
        "font-src 'self'",
        "media-src 'self' blob:",
        "connect-src 'none'",
        "worker-src 'self' blob:",
        "frame-src 'none'",
        "object-src 'none'",
        "base-uri 'self'",
        "form-action 'none'",
    ].join("; ");
}

/** Move every root-relative asset URL in the page to the demo base (/demo/). */
export function rebaseDemoHtml(html) {
    return html.replace(/(\b(?:src|href)=["'])\/(?!\/|demo\/)/gi, "$1/demo/");
}

/** Add the demo page's robots and CSP metas, before any script in the head. Idempotent. */
export function injectDemoHead(html) {
    const cspMarkup = `<meta http-equiv="Content-Security-Policy" content="${demoContentSecurityPolicy()}">`;
    if (html.includes(DEMO_ROBOTS_META) && html.includes(cspMarkup)) return html;
    const withoutOld = html
        .replace(/<meta\s+name=["']robots["'][^>]*>\s*/gi, "")
        .replace(/<meta\s+http-equiv=["']Content-Security-Policy["'][^>]*>\s*/gi, "");
    const metas = `${DEMO_ROBOTS_META}\n    ${cspMarkup}`;
    const charset = withoutOld.match(/<meta\s+charset=["'][^"']+["']\s*\/?>/i);
    if (charset && charset.index !== undefined) {
        const at = charset.index + charset[0].length;
        return `${withoutOld.slice(0, at)}\n    ${metas}${withoutOld.slice(at)}`;
    }
    if (/<head[^>]*>/i.test(withoutOld)) {
        return withoutOld.replace(/<head([^>]*)>/i, `<head$1>\n    ${metas}`);
    }
    throw new Error("demo index.html has no <head>");
}

/** The unused PDF/font bundle files the demo drops. */
export function isPrunedDemoFile(rel) {
    const name = rel.replaceAll("\\", "/");
    if (name.endsWith(".map")) return true;
    if (/^assets\/pdf\.worker\.min-[^/]+\.mjs$/.test(name)) return true;
    if (name.endsWith(".bcmap")) return true;
    if (name === "fonts/hacknerdmono-symbols.woff2") return true;
    if (/\.(ttf|pfb)$/i.test(name)) return true;
    return false;
}

function walk(dir) {
    const files = [];
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) files.push(...walk(full));
        else files.push(full);
    }
    return files;
}

/** Remove the unused files from a built demo bundle; returns their bundle-relative paths. */
export function pruneDemoBundle(dir) {
    const removed = [];
    for (const full of walk(dir)) {
        const rel = path.relative(dir, full).replaceAll("\\", "/");
        if (isPrunedDemoFile(rel)) {
            fs.rmSync(full, { force: true });
            removed.push(rel);
        }
    }
    for (const full of walk(dir)) {
        if (fs.statSync(full).isDirectory() && fs.readdirSync(full).length === 0) {
            fs.rmdirSync(full);
        }
    }
    return removed.sort();
}

/** Check the built bundle against the landing's fetch-demo contract. Throws with the first miss. */
export function verifyDemoBundle(dir) {
    const indexPath = path.join(dir, "index.html");
    if (!fs.existsSync(indexPath)) throw new Error(`no index.html in ${dir}`);
    const html = fs.readFileSync(indexPath, "utf8");
    if (!/<meta\s+name=["']robots["']\s+content=["']noindex["']/i.test(html)) {
        throw new Error("index.html has no robots noindex meta");
    }
    const csp = html.match(/<meta\s+http-equiv=["']Content-Security-Policy["']\s+content=(["'])([\s\S]*?)\1/i);
    if (!csp) throw new Error("index.html has no Content-Security-Policy meta");
    if (!/connect-src\s+'none'/.test(csp[2])) throw new Error("CSP meta does not carry connect-src 'none'");
    if (!/default-src\s+'self'/.test(csp[2])) throw new Error("CSP meta does not carry default-src 'self'");
    if (!/(?:src|href)=["']\/demo\//.test(html)) throw new Error(`index.html assets are not under ${DEMO_BASE}`);
    const stray = [...html.matchAll(/\b(?:src|href)=["']\/(?!\/|demo\/)[^"']*/gi)].map((m) => m[0]);
    if (stray.length) throw new Error(`index.html has root URLs outside ${DEMO_BASE}: ${stray.slice(0, 3).join(", ")}`);
    const files = walk(dir).map((full) => path.relative(dir, full).replaceAll("\\", "/"));
    const maps = files.filter((name) => name.endsWith(".map"));
    if (maps.length) throw new Error(`source maps are in the bundle: ${maps.slice(0, 3).join(", ")}`);
    const pruned = files.filter((name) => isPrunedDemoFile(name));
    if (pruned.length) throw new Error(`unused files are in the bundle: ${pruned.slice(0, 3).join(", ")}`);
    return { files: files.length, pruned: pruned.length };
}
