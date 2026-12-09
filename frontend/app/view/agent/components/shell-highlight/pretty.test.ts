// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { parse } from "unbash";
import { MAX_PRETTY_CHARS, layOut, prettyCommand } from "./pretty";

/** The syntax tree without positions or source text: what the shell would run. */
function same(a: string, b: string): boolean {
    const shape = (s: string) => JSON.stringify(parse(s), (k, v) => (["pos", "end", "text", "inner", "_part"].includes(k) ? undefined : v));
    return shape(a) === shape(b);
}

// Commands of the kinds agents write, with how they are laid out. `null` is "shown as it is".
const TABLE: [name: string, input: string, output: string | null][] = [
    ["a chain splits at && and ||, a short pipeline stays on its line", "cmd1 | cmd2 && cmd3 || cmd4", "cmd1 | cmd2 &&\n  cmd3 ||\n  cmd4"],
    ["a list at ; is one command per line", "ls; ls", "ls\nls"],
    ["a trailing & stays with its command", "sleep 1 & wait", "sleep 1 &\nwait"],
    ["a comment on a line and one of its own stay where they were", "cd /tmp && ls -la | grep foo; echo done # trailing\n# own line\nmake -j4", "cd /tmp &&\n  ls -la | grep foo\necho done # trailing\n# own line\nmake -j4"],
    ["blank lines collapse to one comment gap", "echo a # c1\n\n\necho b", "echo a # c1\necho b"],
    ["a for loop's body is indented", "for f in a b; do echo $f; done", "for f in a b; do\n  echo $f\ndone"],
    ["a comment in a loop body stays in it", "for f in *.txt; do\n  # comment in body\n  echo $f\ndone", null],
    ["a while loop keeps its input redirection", 'while read l; do echo "$l"; done < file.txt', 'while read l; do\n  echo "$l"\ndone < file.txt'],
    ["if, elif and else", "if [ -f x ]; then echo y; else echo z; fi", "if [ -f x ]; then\n  echo y\nelse\n  echo z\nfi"],
    ["elif is kept", "if true; then\n  echo a\nelif false; then echo b\nfi", "if true; then\n  echo a\nelif false; then\n  echo b\nfi"],
    ["case items and their terminators", "case $x in a) echo a;; b|c) echo bc;; esac", "case $x in\n  a)\n    echo a\n  ;;\n  b | c)\n    echo bc\n  ;;\nesac"],
    ["a function and a case", "f() { echo hi; }\necho done", "f() {\n  echo hi\n}\necho done"],
    ["a brace group keeps its redirection", "{ a; b; } > /dev/null", "{\n  a\n  b\n} > /dev/null"],
    ["a subshell", "(cd /x && make) || echo failed", "(\n  cd /x &&\n    make\n) ||\n  echo failed"],
    ["a long chain breaks at && and wraps a long command before a flag", 'git add -A && git commit -m "a long message that goes on and on" --author "Someone <a@b.c>" --no-verify && git push origin main --force-with-lease', 'git add -A &&\n  git commit -m "a long message that goes on and on" \\\n    --author "Someone <a@b.c>" --no-verify &&\n  git push origin main --force-with-lease'],
    ["a long pipeline breaks before each |", "cat /var/log/syslog | grep -i error | sort | uniq -c | sort -rn | head -n 50 | awk '{print $2}' | tr '\\n' ','", "cat /var/log/syslog \\\n  | grep -i error \\\n  | sort \\\n  | uniq -c \\\n  | sort -rn \\\n  | head -n 50 \\\n  | awk '{print $2}' \\\n  | tr '\\n' ','"],
    ["a long argument list wraps before flags", "npm test -- --run --reporter=verbose --maxWorkers=2 --coverage --coverage.reporter=text --coverage.include=src/**", "npm test -- --run --reporter=verbose --maxWorkers=2 --coverage \\\n  --coverage.reporter=text --coverage.include=src/**"],
    ["a ; or && in quotes or an expansion is not a separator", 'echo "a;b" \'c && d\' ${x:-a;b} && ls', 'echo "a;b" \'c && d\' ${x:-a;b} &&\n  ls'],
    ["a Windows path is one word", "cd C:\\Users\\dev\\agents && dir", "cd C:\\Users\\dev\\agents &&\n  dir"],
    ["a string that spans lines is kept whole", 'echo "multi\nline" && echo ok', 'echo "multi\nline" &&\n  echo ok'],
    ["a negated pipeline", "! grep -q x file && echo no", "! grep -q x file &&\n  echo no"],
    ["a command substitution is not split", "x=$(date +%s; echo hi) && echo $x", "x=$(date +%s; echo hi) &&\n  echo $x"],
    ["2>&1 and a file redirection stay with their command", "make 2>&1 > out.txt && echo ok", "make 2>&1 > out.txt &&\n  echo ok"],
    // Already laid out, or not changed by a layout.
    ["a simple command", "echo hi", null],
    ["a pipeline that fits", "ls -la | wc -l", null],
    ["assignments before a command", "x=1 y=2 env | sort", null],
    ["a here-document and the command that has it are copied exactly", "cat <<'EOF' | grep a\nhello && there; # not a comment\nEOF\necho after", null],
    ["a here-document in a chain is copied exactly, what follows is laid out", "cd /x && cat > f <<'EOF'\nhi\nEOF\nls; ls", "cd /x && cat > f <<'EOF'\nhi\nEOF\nls\nls"],
    ["a [[ ]] test is left as it is", "[[ -f x && -d y ]] && echo yes", "[[ -f x && -d y ]] &&\n  echo yes"],
];

describe("prettyCommand", () => {
    for (const [name, input, output] of TABLE) {
        it(`${name}`, () => {
            expect(layOut(input)).toBe(output);
            if (output !== null) {
                // It means the same, and laying it out again changes nothing.
                expect(same(input, output)).toBe(true);
                expect(layOut(output)).toBeNull();
            }
        });
    }

    it("shows the original when a comment is in a place the layout does not keep", () => {
        expect(layOut("ls | # c\n grep x")).toBeNull();
        expect(layOut("ls &&\n  # between\n  echo a")).toBeNull();
    });

    it("shows the original for a command that does not parse, is too long, or has a carriage return", () => {
        expect(layOut("echo 'unterminated && ls")).toBeNull();
        expect(layOut("echo a; " + "x".repeat(MAX_PRETTY_CHARS))).toBeNull();
        expect(layOut("echo a;\r\necho b")).toBeNull();
        expect(layOut("")).toBeNull();
    });

    it("never changes a word, a quoted string or a here-document", () => {
        const input = "cd /x && cat <<'EOF' > f\n  keep   this\texactly && ; |\nEOF\necho 'a  b' \"c  d\" $(  e  ) ; ls";
        const out = layOut(input);
        expect(out).not.toBeNull();
        for (const piece of ["  keep   this\texactly && ; |\n", "'a  b'", '"c  d"', "$(  e  )"]) expect(out).toContain(piece);
    });

    it("the syntax tree is the same for every command in the table that is laid out", () => {
        for (const [, input, output] of TABLE) if (output) expect(same(input, output)).toBe(true);
        // The check is not blind: a different command is a different tree.
        expect(same("a && b", "a || b")).toBe(false);
        expect(same("echo a", "echo b")).toBe(false);
        expect(same("a; b", "a & b")).toBe(false);
    });

    it("remembers a command's layout", () => {
        const command = "git add -A && git commit -m x && git push";
        const first = prettyCommand(command);
        expect(first).toBe("git add -A &&\n  git commit -m x &&\n  git push");
        expect(prettyCommand(command)).toBe(first);
        expect(prettyCommand("echo hi")).toBeNull();
    });
});
