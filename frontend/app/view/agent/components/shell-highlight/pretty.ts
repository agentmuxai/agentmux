// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Bash command laid out for reading: one command per line at `;`, `&&` and `||`, a long pipeline broken before
 * each `|`, bodies of `for`, `while`, `if`, `case`, `{ }`, `( )` and functions indented two spaces, and a long
 * argument list wrapped before a flag with ` \`.
 *
 * Display only. The text that runs, is copied or is shown for approval is always the original command. Every word,
 * quoted string, redirection, here-document and comment between commands is copied from the original byte for byte; only
 * the white space between commands changes. A command this cannot lay out safely is returned as `null` and shown as it
 * is: one that does not parse, is too long, or has a comment or a construct in a place this does not handle, and any
 * whose laid-out form does not parse to the same syntax tree as the original (checked on every call).
 */

import { parse, type CaseItem, type Command, type CompoundList, type Node, type Redirect, type Statement } from "unbash";

/** Longer commands are shown as they are. */
export const MAX_PRETTY_CHARS = 20_000;
/** Where a command or a pipeline is wrapped. */
const WIDTH = 80;
const STEP = "  ";

class Bail extends Error {}
const bail = (): never => {
    throw new Bail("not laid out");
};

const CACHE_LIMIT = 100;
const cache = new Map<string, string | null>();

/**
 * `command` laid out, or `null` to show it unchanged (it is already laid out, does not parse, is too long, or cannot be
 * laid out safely). Remembered per command, so a row hovered again costs nothing.
 */
export function prettyCommand(command: string): string | null {
    if (cache.has(command)) {
        const hit = cache.get(command) ?? null;
        cache.delete(command);
        cache.set(command, hit);
        return hit;
    }
    const laid = layOut(command);
    if (command.length <= MAX_PRETTY_CHARS) {
        cache.set(command, laid);
        if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value as string);
    }
    return laid;
}

/** [`prettyCommand`] without the memo. */
export function layOut(source: string): string | null {
    if (!source || source.length > MAX_PRETTY_CHARS || source.includes("\r") || !source.includes(" ")) return null;
    try {
        const script = parse(source);
        if (script.errors?.length) return null;
        const out = new Layout(source).script(script.commands);
        if (out === source || count(out, "#") !== count(source, "#")) return null;
        const again = parse(out);
        if (again.errors?.length || shape(again) !== shape(script)) return null;
        return out;
    } catch (e) {
        if (e instanceof Bail) return null;
        // A parser or layout bug must never reach the person: the original stays.
        return null;
    }
}

const count = (text: string, ch: string): number => text.split(ch).length - 1;

/** The syntax tree without positions or source text: what the shell would run. */
function shape(node: unknown): string {
    return JSON.stringify(node, (key, value) => (key === "pos" || key === "end" || key === "text" || key === "inner" || key === "_part" ? undefined : value));
}

/** What `NODE_KEYS` descends into when looking for here-documents. */
const NODE_KEYS = ["commands", "command", "clause", "then", "else", "body", "items"] as const;

function heredocs(node: unknown, found: Redirect[] = []): Redirect[] {
    if (!node || typeof node !== "object") return found;
    if (Array.isArray(node)) {
        node.forEach((n) => heredocs(n, found));
        return found;
    }
    const n = node as Record<string, unknown>;
    for (const r of (n.redirects as Redirect[] | undefined) ?? []) if (r.operator === "<<" || r.operator === "<<-") found.push(r);
    for (const key of NODE_KEYS) if (n[key]) heredocs(n[key], found);
    return found;
}

interface Comment {
    text: string;
    /** On the line of the command before it. */
    trailing: boolean;
    blankBefore: boolean;
}

class Layout {
    constructor(private readonly src: string) {}

    private slice(n: { pos: number; end: number }): string {
        return this.src.slice(n.pos, n.end);
    }

    script(statements: Statement[]): string {
        const { text, next } = this.list(statements, "", 0, [], true);
        if (next !== this.src.length) bail();
        return text;
    }

    /**
     * The statements of one list, in order, with the comments that sit between them: `leading` before the first, the ones in
     * the text after the last (when `tail`), and the ones in each gap. `from` is where the list's text starts; `next` is
     * where the text after it stops being white space, `;` and comments. A comment anywhere else (inside a pipeline, after
     * a `case` pattern) makes the whole command be shown as it is.
     */
    private list(statements: Statement[], ind: string, from: number, leading: Comment[], tail: boolean): { text: string; next: number } {
        const lines: string[] = [];
        const add = (c: Comment, blank: boolean): void => {
            if (c.trailing && lines.length) lines[lines.length - 1] += ` ${c.text}`;
            else {
                if (blank && c.blankBefore && lines.length) lines.push("");
                lines.push(ind + c.text);
            }
        };
        leading.forEach((c) => add(c, true));
        let cursor = from;
        for (const st of statements) {
            if (cursor > st.pos) bail();
            const gap = this.gapText(this.src.slice(cursor, st.pos), cursor > 0 && lines.length > 0);
            gap.forEach((c) => add(c, true));
            if (!gap.length && lines.length > 0 && this.blankLine(cursor, st.pos)) lines.push("");
            const { text, end } = this.statement(st, ind);
            lines.push(text);
            cursor = end;
        }
        let next = cursor;
        if (tail) {
            const after = this.tailComments(cursor);
            after.comments.forEach((c) => add(c, true));
            next = after.next;
        }
        return { text: lines.join("\n"), next };
    }

    /** A body between its opening keyword (`opener`, matched at `from`) and its first statement, with the comments there. */
    private block(list: CompoundList, ind: string, from: number, opener: RegExp): { text: string; next: number } {
        const m = opener.exec(this.src.slice(from, list.pos));
        if (!m) return bail();
        const leading = this.gapText(this.src.slice(from + m[0].length, list.pos), false);
        return this.list(list.commands, ind + STEP, list.pos, leading, true);
    }

    /** Whether there is an empty line between `a` and `b`. */
    private blankLine(a: number, b: number): boolean {
        return /\n[ \t]*\n/.test(this.src.slice(a, b));
    }

    /**
     * The comments in `text`, which holds nothing else but white space and `;`. A comment on the line of the command before
     * it is `trailing` when `after` says there is one.
     */
    private gapText(text: string, after: boolean): Comment[] {
        const out: Comment[] = [];
        let newlines = 0;
        let sawNewline = false;
        const re = /[ \t]+|;|\n|#[^\n]*/gy;
        let at = 0;
        while (at < text.length) {
            re.lastIndex = at;
            const m = re.exec(text);
            if (!m) return bail();
            at = re.lastIndex;
            const t = m[0];
            if (t === "\n") {
                newlines++;
                sawNewline = true;
            } else if (t[0] === "#") {
                out.push({ text: t.trimEnd(), trailing: !sawNewline && after, blankBefore: newlines >= 2 });
                newlines = 0;
            }
        }
        return out;
    }

    /** The comments after `from` up to the next thing that is not white space, `;` or a comment, and where that starts. */
    private tailComments(from: number): { comments: Comment[]; next: number } {
        const re = /[ \t]+|;(?!;|&)|\n|#[^\n]*/gy;
        let at = from;
        for (;;) {
            re.lastIndex = at;
            const m = re.exec(this.src);
            if (!m) break;
            at = re.lastIndex;
        }
        return { comments: this.gapText(this.src.slice(from, at), from > 0), next: at };
    }

    /** One statement, laid out at `ind`, and where its text ends (past its here-documents). */
    private statement(st: Statement, ind: string): { text: string; end: number } {
        const bodies = heredocs(st);
        if (bodies.length) {
            const end = this.heredocEnd(st, bodies);
            return { text: ind + this.src.slice(st.pos, end), end };
        }
        const body = this.node(st.command, ind);
        if (body === null) return { text: ind + this.slice(st), end: st.end };
        let text = body;
        if (st.redirects.length) text += " " + st.redirects.map((r) => this.slice(r)).join(" ");
        if (st.background) text += " &";
        return { text: ind + text, end: st.end };
    }

    /** The end of the last here-document body of `st`: after the line that closes it. */
    private heredocEnd(st: Statement, bodies: Redirect[]): number {
        let end = st.end;
        let prev: { r: Redirect; bodyEnd: number } | null = null;
        for (const r of bodies) {
            const sameLine = prev !== null && !this.src.slice(prev.r.end, r.pos).includes("\n");
            let at: number;
            if (sameLine && prev) at = prev.bodyEnd + 1;
            else {
                const nl = this.src.indexOf("\n", r.end);
                if (nl < 0) return this.src.length;
                at = nl + 1;
            }
            const delim = r.target?.value ?? "";
            const strip = r.operator === "<<-";
            let bodyEnd = -1;
            while (at <= this.src.length) {
                let eol = this.src.indexOf("\n", at);
                if (eol < 0) eol = this.src.length;
                const line = this.src.slice(at, eol);
                if ((strip ? line.replace(/^\t+/, "") : line) === delim) {
                    bodyEnd = eol;
                    break;
                }
                if (eol >= this.src.length) break;
                at = eol + 1;
            }
            if (bodyEnd < 0) return this.src.length;
            prev = { r, bodyEnd };
            end = Math.max(end, bodyEnd);
        }
        return end;
    }

    /**
     * `node` laid out, its first line at the current position and the rest at `ind`; `null` for a construct that is shown as it
     * is. `cont` is the indent of the lines that continue the node (`ind` plus a step when it is not the first line).
     */
    private node(n: Node, ind: string): string | null {
        switch (n.type) {
            case "Command":
                return this.command(n, ind);
            case "Pipeline":
                return this.pipeline(n, ind);
            case "AndOr":
                return this.andOr(n, ind);
            case "BraceGroup":
                return this.group("{", "}", n.body, ind, n.pos);
            case "Subshell":
                return this.group("(", ")", n.body, ind, n.pos);
            case "If":
                return this.ifNode(n, ind);
            case "For":
                return this.loop(`for ${this.slice(n.name)}${this.forWords(n)}`, n.body, ind, n.wordlist.length ? n.wordlist[n.wordlist.length - 1].end : n.name.end);
            case "While":
                return this.loop(`${n.kind} ${this.clause(n.clause)}`, n.body, ind, n.clause.end);
            case "Case":
                return this.caseNode(n, ind);
            case "Function": {
                if (!/^[A-Za-z_][\w.-]*\s*\(\s*\)/.test(this.slice(n)) || n.body.type !== "BraceGroup") return null;
                const body = this.node(n.body, ind);
                if (body === null) return null;
                const redirects = n.redirects.length ? " " + n.redirects.map((r) => this.slice(r)).join(" ") : "";
                return `${this.slice(n.name)}() ${body}${redirects}`;
            }
            default:
                return null;
        }
    }

    private forWords(n: { name: { end: number }; wordlist: { pos: number; end: number }[]; body: CompoundList; pos: number }): string {
        const header = this.src.slice(n.name.end, n.body.pos);
        if (!/^\s*in\b/.test(header)) return "";
        return " in" + n.wordlist.map((w) => " " + this.slice(w)).join("");
    }

    /** A one-line clause (`while`, `if`): its commands joined with `; `. */
    private clause(list: CompoundList): string {
        const one = list.commands.map((s) => this.oneLine(s));
        return one.join("; ");
    }

    /** A statement that has to stay on one line (a clause) in its original form when it is short, else not handled. */
    private oneLine(st: Statement): string {
        if (heredocs(st).length || st.background || st.redirects.length) return bail();
        const text = this.slice(st).replace(/\s*\n\s*/g, " ");
        if (text.includes("\n") || this.slice(st).includes("\n")) return bail();
        return text;
    }

    private loop(head: string, body: CompoundList, ind: string, headEnd: number): string {
        const inner = this.block(body, ind, headEnd, /^[\s;]*do\b/);
        return `${head}; do\n${inner.text}\n${ind}done`;
    }

    private group(open: string, close: string, body: CompoundList, ind: string, from: number): string {
        const inner = this.block(body, ind, from, /^\s*[{(]/);
        return `${open}\n${inner.text}\n${ind}${close}`;
    }

    private ifNode(n: Node & { type: "If" }, ind: string): string {
        let then = this.block(n.then, ind, n.clause.end, /^[\s;]*then\b/);
        let out = `if ${this.clause(n.clause)}; then\n${then.text}`;
        let rest: typeof n.else = n.else;
        while (rest && rest.type === "If") {
            then = this.block(rest.then, ind, rest.clause.end, /^[\s;]*then\b/);
            out += `\n${ind}elif ${this.clause(rest.clause)}; then\n${then.text}`;
            rest = rest.else;
        }
        if (rest && rest.type === "CompoundList") {
            out += `\n${ind}else\n${this.list(rest.commands, ind + STEP, rest.pos, this.elseLead(then.next, rest.pos), true).text}`;
        }
        return `${out}\n${ind}fi`;
    }

    /** The comments between an `else` (which starts at `from`) and its first statement. */
    private elseLead(from: number, to: number): Comment[] {
        const m = /^else\b/.exec(this.src.slice(from, to));
        return m ? this.gapText(this.src.slice(from + m[0].length, to), false) : bail();
    }

    private caseNode(n: Node & { type: "Case" }, ind: string): string {
        const items = n.items.map((it: CaseItem) => {
            const pats = it.pattern.map((p) => this.slice(p)).join(" | ");
            const body = it.body.commands.length ? `\n${this.list(it.body.commands, ind + STEP + STEP, it.body.pos, [], false).text}\n${ind + STEP}${it.terminator ?? ";;"}` : ` ${it.terminator ?? ";;"}`;
            return `${ind + STEP}${pats})${body}`;
        });
        return `case ${this.slice(n.word)} in${items.length ? "\n" + items.join("\n") : ""}\n${ind}esac`;
    }

    /** A command's words, assignments and redirections in the order they were written, wrapped before flags when long. */
    private command(c: Command, ind: string): string {
        const parts: { pos: number; text: string; redirect: boolean }[] = [
            ...c.prefix.map((a) => ({ pos: a.pos, text: this.slice(a), redirect: false })),
            ...(c.name ? [{ pos: c.name.pos, text: this.slice(c.name), redirect: false }] : []),
            ...c.suffix.map((w) => ({ pos: w.pos, text: this.slice(w), redirect: false })),
            ...c.redirects.map((r) => ({ pos: r.pos, text: this.slice(r), redirect: true })),
        ].sort((a, b) => a.pos - b.pos);
        const oneLine = parts.map((p) => p.text).join(" ");
        if (ind.length + oneLine.length <= WIDTH || oneLine.includes("\n") || parts.some((p) => p.text.includes("\n"))) return oneLine;
        // Units: a flag with the words that follow it (its value), a redirection on its own; the first unit is the name and
        // whatever precedes the first flag.
        const units: string[][] = [[]];
        parts.forEach((p, i) => {
            const flag = !p.redirect && /^-./.test(p.text) && i > 0;
            if (flag || p.redirect) units.push([]);
            units[units.length - 1].push(p.text);
        });
        const lines: string[] = [];
        let line = "";
        for (const unit of units) {
            const text = unit.join(" ");
            if (line === "") line = text;
            else if (ind.length + (lines.length ? STEP.length : 0) + line.length + 1 + text.length + 2 <= WIDTH) line += " " + text;
            else {
                lines.push(line);
                line = text;
            }
        }
        lines.push(line);
        return lines.map((l, i) => (i === 0 ? l : ind + STEP + l)).join(" \\\n");
    }

    /** One command of a pipeline or a chain: laid out, or as written when it is a construct this does not lay out. */
    private part(c: Node, ind: string): string | null {
        const laid = this.node(c, ind);
        if (laid !== null) return laid;
        return heredocs(c).length ? null : this.slice(c);
    }

    private pipeline(p: Node & { type: "Pipeline" }, ind: string): string | null {
        const items = p.commands.map((c) => this.part(c, ind));
        if (items.some((i) => i === null || i.includes("\n"))) return null;
        const head = (p.time ? "time " : "") + (p.negated ? "! " : "");
        const flat = head + items.reduce((acc, item, i) => (i === 0 ? item! : `${acc} ${p.operators[i - 1]} ${item}`), "");
        if (ind.length + flat.length <= WIDTH) return flat;
        return head + items.map((item, i) => (i === 0 ? item : `${ind}${STEP}${p.operators[i - 1]} ${item}`)).join(" \\\n");
    }

    private andOr(a: Node & { type: "AndOr" }, ind: string): string | null {
        const items = a.commands.map((c, i) => this.part(c, i === 0 ? ind : ind + STEP));
        if (items.some((i) => i === null)) return null;
        return items.map((item, i) => (i === a.commands.length - 1 ? item : `${item} ${a.operators[i]}`)).map((t, i) => (i === 0 ? t : ind + STEP + t)).join("\n");
    }
}
