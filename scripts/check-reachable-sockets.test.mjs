// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/check-reachable-sockets.mjs, on a small tree of its own and on this repository.

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { check, LIST, opensOn } from "./check-reachable-sockets.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const made = [];
afterEach(() => made.splice(0).forEach((d) => rmSync(d, { recursive: true, force: true })));

function tree(source, places) {
    const root = mkdtempSync(join(tmpdir(), "reachable-"));
    made.push(root);
    mkdirSync(join(root, "crates/x/src"), { recursive: true });
    mkdirSync(join(root, "scripts"));
    writeFileSync(join(root, "crates/x/src/lib.rs"), source);
    writeFileSync(join(root, LIST), JSON.stringify({ places }));
    return root;
}

describe("check-reachable-sockets", () => {
    it("sees a socket at every address or at one it can't tell, and not one of this computer only", () => {
        expect(opensOn('let l = TcpListener::bind("0.0.0.0:0").unwrap();')).toBe("TcpListener::bind");
        expect(opensOn("let l = std::net::UdpSocket::bind((ip, port))?;")).toBe("std::net::UdpSocket::bind");
        expect(opensOn("    sock.bind(&any.into())?;")).toBe("sock.bind");
        expect(opensOn("let d = mdns_sd::ServiceDaemon::new();")).toBe("mdns_sd::ServiceDaemon::new");
        expect(opensOn('let l = TcpListener::bind("127.0.0.1:0").unwrap();')).toBeNull();
        expect(opensOn("let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;")).toBeNull();
        expect(opensOn('// let l = TcpListener::bind("0.0.0.0:0");')).toBeNull();
    });

    it("names a new place by file and line, with what to do", () => {
        const [problem, ...more] = check(tree('fn t() {\n    let l = TcpListener::bind("0.0.0.0:0");\n}\n', []));
        expect(more).toEqual([]);
        expect(problem).toContain("crates/x/src/lib.rs:2: TcpListener::bind");
        expect(problem).toContain("real_network");
    });

    it("is exact: a second place beside a listed one fails, and so does a row nothing matches", () => {
        const row = ["crates/x/src/lib.rs", "TcpListener::bind", 1, "switched", "a reason"];
        expect(check(tree('TcpListener::bind("0.0.0.0:0");\n', [row]))).toEqual([]);
        expect(check(tree('TcpListener::bind("0.0.0.0:0");\nTcpListener::bind(addr);\n', [row]))[0]).toContain("is there 2 times");
        expect(check(tree("", [row]))[0]).toContain("is there 0 times");
    });

    it("holds for this repository", () => {
        expect(check(ROOT)).toEqual([]);
    }, 30_000);

    it("CI runs the check, and asks for the tests behind the switch wherever it runs the Rust tests", () => {
        const read = (f) => readFileSync(join(ROOT, ".github/workflows", f), "utf8").replace(/\r\n/g, "\n");
        expect(read("ci-pr.yml")).toContain("run: node scripts/check-reachable-sockets.mjs");
        for (const f of ["ci-pr.yml", "ci-nightly-build.yml"]) expect(read(f)).toMatch(/\nenv:\n {2}AGENTMUX_TEST_NETWORK: "1"\n/);
    });
});
