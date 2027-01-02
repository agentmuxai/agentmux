#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-rules.mjs: the rules in docs/rules/ and what is tied to them stay in step: the sentence in the code, the place
// that enforces a rule, its tests and proofs, and the numbers a spec names. It reads text and compiles nothing.
//
//   node scripts/check-rules.mjs                       the check (what CI runs)
//   node scripts/check-rules.mjs --changed <old> <new> the rules that differ between two copies of docs/rules
//
// Specs: SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30.md §3, SPEC_ONE_RULE_EVERYTHING_ELSE_POINTS_TO_IT_2026_12_31.md.

import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isScanPath, langOf, lexSource, normalizeComment, parseAddedLines } from "./check-comment-hygiene.mjs";
import { baseRef } from "./lib/branch-changes.mjs";
import { isMain } from "./lib/is-main.mjs";

export const PAGES = "docs/rules/";
/** The areas that have a page. Named here, so that a page that is deleted or moved fails the check instead of emptying it. */
export const AREAS = ["TRUST"];
const SPECS = "docs/specs/";
const MAX_SENTENCE = 160;
const RETIRED = "Retired numbers";
/** How far down a spec its `**Rule numbers:**` line counts, as for its other header lines. */
const SPEC_HEAD_LINES = 40;

/**
 * The rules of one page: a `### AREA-n` heading, the sentence, then a list with Why, Without it, Place and Evidence.
 * `retired` holds the numbers in the list under "Retired numbers".
 */
export function parsePage(path, text) {
    const rules = [];
    const retired = [];
    const problems = [];
    let rule = null;
    let inRetired = false;
    text.split(/\r?\n/).forEach((line, i) => {
        const at = `${path}:${i + 1}`;
        if (/^#{1,2} /.test(line)) {
            rule = null;
            inRetired = line.replace(/^#+\s*/, "").trim() === RETIRED;
            return;
        }
        const heading = /^###\s+(.*?)\s*$/.exec(line);
        if (heading) {
            const id = /^([A-Z][A-Z0-9]*)-[1-9]\d*$/.exec(heading[1]);
            rule = null;
            if (!id) problems.push(`${at}: the heading of a rule is its number alone, such as TRUST-11`);
            else rules.push((rule = { id: heading[1], area: id[1], at, sentence: "", fields: {} }));
            return;
        }
        if (inRetired) {
            const gone = /^- ([A-Z][A-Z0-9]*-[1-9]\d*)\b/.exec(line);
            if (gone) retired.push({ id: gone[1], at });
            return;
        }
        if (!rule || !line.trim()) return;
        const field = /^- \*\*(Why|Without it|Place|Evidence):\*\* (.+)$/.exec(line);
        if (field) rule.fields[field[1]] = field[2].trim();
        else if (line.startsWith("- ")) problems.push(`${at}: ${rule.id} has a line that is not Why, Without it, Place or Evidence`);
        else rule.sentence = `${rule.sentence} ${line.trim()}`.trim();
    });
    for (const r of rules) {
        if (!r.sentence) problems.push(`${r.at}: ${r.id} has no sentence`);
        if (r.sentence.length > MAX_SENTENCE) problems.push(`${r.at}: ${r.id} is ${r.sentence.length} characters long; a rule has at most ${MAX_SENTENCE}`);
        for (const name of ["Why", "Without it", "Place", "Evidence"]) if (!r.fields[name]) problems.push(`${r.at}: ${r.id} has no "${name}"`);
        r.places = namesIn(r.fields.Place);
        r.evidence = namesIn(r.fields.Evidence);
        if (r.fields.Place && r.places.length !== 1) problems.push(`${r.at}: ${r.id} needs one place, as \`path/to/file.rs::function\``);
        if (r.fields.Evidence && !r.evidence.length) problems.push(`${r.at}: ${r.id} names no test or proof, as \`path/to/file.rs::function\``);
    }
    return { rules, retired, problems };
}

/** The `file::name` pairs in a field. */
function namesIn(field = "") {
    return [...field.matchAll(/`([^`\s]+)::([A-Za-z_]\w*)`/g)].map((m) => ({ file: m[1], name: m[2] }));
}

/** Where the item `name` is in a lexed Rust file: `{ first, def, last }` (0-based), comments and attributes above it included. */
export function itemsNamed(lines, info, name) {
    const def = new RegExp(`^(\\s*)(?:pub(?:\\([^)]*\\))?\\s+)?(?:(?:default|async|const|unsafe)\\s+)*(?:fn|struct|enum|trait|type|const|static|mod)\\s+${name}\\b`);
    const out = [];
    lines.forEach((line, i) => {
        const m = info.lines[i]?.code && def.exec(line);
        if (!m) return;
        let first = i;
        while (first > 0 && (/^\s*#!?\[/.test(lines[first - 1]) || (info.lines[first - 1].text.trim() && !info.lines[first - 1].code))) first--;
        let last = i;
        if (!/[;}]\s*$/.test(line)) while (last < lines.length - 1 && !lines[last].startsWith(`${m[1]}}`)) last++;
        out.push({ first, def: i, last });
    });
    return out;
}

const TEST_ATTRIBUTE = /#\[\s*(?:[\w:]+::)?(?:test|proof)\b/;

/**
 * What is out of step, one message each. `read(path)` gives a file's text or null, `pages` are the paths of the rules pages,
 * `naming` the source files that may name a number, `specs` the specs that may.
 */
export function check({ read, pages, naming, specs = [], areas = AREAS }) {
    const problems = [];
    const rules = new Map();
    const retired = new Map();
    for (const path of pages) {
        const page = parsePage(path, read(path) ?? "");
        problems.push(...page.problems);
        for (const rule of page.rules) {
            if (rules.has(rule.id)) problems.push(`${rule.at}: ${rule.id} is used twice; it is also at ${rules.get(rule.id).at}`);
            else rules.set(rule.id, rule);
        }
        for (const gone of page.retired) retired.set(gone.id, gone);
    }
    for (const [id, gone] of retired) if (rules.has(id)) problems.push(`${gone.at}: ${id} is retired, and it is still a rule at ${rules.get(id).at}`);

    const lexed = new Map();
    const source = (path) => {
        if (!lexed.has(path)) {
            const text = read(path);
            lexed.set(path, text === null ? null : { lines: text.split(/\r?\n/), info: lexSource(text, langOf(path)) });
        }
        return lexed.get(path);
    };

    const onPages = new Set([...rules.keys()].map((id) => id.split("-")[0]));
    for (const area of areas) if (!onPages.has(area)) problems.push(`${PAGES}: no page has a rule of ${area}`);
    for (const area of onPages) if (!areas.includes(area)) problems.push(`${PAGES}: ${area} is not in AREAS in scripts/check-rules.mjs`);
    const number = new RegExp(`\\b(?:${areas.join("|")})-[1-9]\\d*\\b(:?)`, "g");
    const unknown = (id, at) => {
        if (retired.has(id)) problems.push(`${at}: ${id} is retired (${retired.get(id).at})`);
        else if (!rules.has(id)) problems.push(`${at}: ${id} is on no page in ${PAGES}`);
    };

    /** The lines on which a file states a rule in full, by number. */
    const stated = new Map();
    for (const path of naming) {
        const file = source(path);
        file?.info.lines.forEach((l, i) => {
            for (const m of l.text.matchAll(number)) {
                const id = m[0].replace(/:$/, "");
                const at = `${path}:${i + 1}`;
                unknown(id, at);
                if (!m[1] || !rules.has(id)) continue;
                stated.set(`${path}\0${id}`, [...(stated.get(`${path}\0${id}`) ?? []), i]);
                const { sentence } = rules.get(id);
                let said = normalizeComment(l.text.slice(m.index + m[0].length));
                for (let j = i + 1; said.length < sentence.length && file.info.lines[j]?.text.trim() && !file.info.lines[j].code; j++) {
                    said = `${said} ${normalizeComment(file.info.lines[j].text)}`.trim();
                }
                if (said !== sentence && !said.startsWith(`${sentence} `)) {
                    problems.push(`${at}: ${id} differs from its page. A rule changes on its page (${rules.get(id).at}), in the code and in its test together. The page says:\n    ${sentence}`);
                }
            }
        });
    }

    for (const rule of rules.values()) {
        for (const { file, name } of rule.places) {
            const found = source(file) && itemsNamed(source(file).lines, source(file).info, name);
            if (!found?.length) problems.push(`${rule.at}: the place of ${rule.id}, ${file}::${name}, doesn't exist`);
            else if (!(stated.get(`${file}\0${rule.id}`) ?? []).some((line) => found.some((f) => line >= f.first && line <= f.last))) {
                problems.push(`${rule.at}: ${file}::${name} doesn't carry the line of ${rule.id}. Add it where the rule is enforced:\n    // ${rule.id}: ${rule.sentence}`);
            }
        }
        for (const { file, name } of rule.evidence) {
            const found = source(file) && itemsNamed(source(file).lines, source(file).info, name);
            if (!found?.length) problems.push(`${rule.at}: the evidence of ${rule.id}, ${file}::${name}, doesn't exist`);
            else {
                // Only code counts: `// #[test]` is an attribute somebody turned off.
                const attributes = found.map((f) => source(file).lines.slice(f.first, f.def).filter((_, i) => source(file).info.lines[f.first + i].code).map((l) => l.replace(/\/\/.*/, "")));
                const tests = attributes.filter((above) => above.some((l) => TEST_ATTRIBUTE.test(l)));
                const what = `${rule.at}: the evidence of ${rule.id}, ${file}::${name},`;
                if (!tests.length) problems.push(`${what} is not a test or a proof`);
                else if (tests.every((above) => above.some((l) => /#\[\s*ignore\b/.test(l)))) problems.push(`${what} is ignored, so nothing runs it`);
            }
        }
    }

    for (const path of specs) {
        (read(path) ?? "").split(/\r?\n/).slice(0, SPEC_HEAD_LINES).forEach((line, i) => {
            if (!line.startsWith("**Rule numbers:**")) return;
            const ids = [...line.matchAll(number)].map((m) => m[0].replace(/:$/, ""));
            // A later spec may name a retired number: it is the one that retired it.
            for (const id of ids) if (!retired.has(id)) unknown(id, `${path}:${i + 1}`);
        });
    }
    return { problems, rules, retired };
}

/**
 * The rules whose test or proof a `git diff -U1` touches. One line of context counts a hunk that only removes lines; the
 * first and last line of a test don't count, or a new test beside it would.
 */
export function evidenceTouched(rules, read, diff) {
    const touched = parseAddedLines(diff);
    const hit = ({ file, name }) => {
        const text = touched.has(file) ? read(file) : null;
        if (text === null) return false;
        const items = itemsNamed(text.split(/\r?\n/), lexSource(text, langOf(file)), name);
        return items.some((f) => [...touched.get(file)].some((n) => n > f.first + 1 && n <= f.last));
    };
    return [...rules.values()].filter((r) => r.evidence.some(hit)).map((r) => r.id);
}

/** How the rules differ between two sets of pages, each `[path, text]`: one line for each that is new, changed, retired or gone. */
export function changedRules(oldPages, newPages) {
    const all = (pages) => {
        const parsed = pages.map(([path, text]) => parsePage(path, text));
        return {
            rules: new Map(parsed.flatMap((p) => p.rules.map((r) => [r.id, r.sentence]))),
            retired: new Set(parsed.flatMap((p) => p.retired.map((r) => r.id))),
        };
    };
    const [before, now] = [all(oldPages), all(newPages)];
    const out = [];
    for (const [id, sentence] of before.rules) {
        if (!now.rules.has(id)) out.push(`${id} ${now.retired.has(id) ? "retired" : "gone"}: ${sentence}`);
        else if (now.rules.get(id) !== sentence) out.push(`${id} changed: ${now.rules.get(id)}`);
    }
    for (const [id, sentence] of now.rules) if (!before.rules.has(id)) out.push(`${id} new: ${sentence}`);
    return out;
}

function main() {
    const args = process.argv.slice(2);
    if (args[0] === "--changed") {
        const pagesIn = (dir) => (existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".md")).map((f) => [f, readFileSync(join(dir, f), "utf8")]) : []);
        if (args.length !== 3) throw new Error("usage: check-rules.mjs --changed <old docs/rules> <new docs/rules>");
        for (const line of changedRules(pagesIn(args[1]), pagesIn(args[2]))) console.log(line);
        return;
    }
    const root = join(dirname(fileURLToPath(import.meta.url)), "..");
    const git = (...a) => execFileSync("git", a, { cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
    const read = (path) => (existsSync(join(root, path)) ? readFileSync(join(root, path), "utf8") : null);
    const tracked = git("ls-files", "-z").split("\0").filter((path) => existsSync(join(root, path)));
    const pages = tracked.filter((path) => path.startsWith(PAGES) && path.endsWith(".md"));
    const own = /^scripts\/check-rules(\.test)?\.mjs$/;
    const named = spawnSync("git", ["grep", "-lE", `(${AREAS.join("|")})-[1-9]`], { cwd: root, encoding: "utf8" }).stdout.split("\n");
    const naming = named.filter((path) => isScanPath(path) && !own.test(path));
    const specs = tracked.filter((path) => path.startsWith(SPECS) && path.endsWith(".md"));
    const { problems, rules } = check({ read, pages, naming, specs });
    for (const problem of problems) console.log(problem);
    if (problems.length) {
        console.log(`::error::rules and what is tied to them are out of step (${problems.length}).`);
        process.exit(1);
    }
    console.log(`${rules.size} rules on ${pages.length} page(s): the code, the tests and the specs agree with them`);

    const base = baseRef(root);
    if (!base) return;
    let diff;
    try {
        diff = git("diff", "-U1", git("merge-base", base, "HEAD").trim(), "--", "*.rs");
    } catch {
        return; // a shallow checkout has no merge base: the note is left out, and the check stands
    }
    const touched = evidenceTouched(rules, read, diff);
    if (touched.length) {
        console.log(`This change touches the test or proof of ${touched.join(", ")}. Break each rule once, watch its test fail, and say so in the pull request.`);
    }
}

if (isMain(import.meta.url)) main();
