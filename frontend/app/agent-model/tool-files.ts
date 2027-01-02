// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The files a tool call names, for the links on its row. Read from the call's own parameters only:
 * what a tool printed never decides what a link opens.
 */

import { fileRangeOf } from "./file-range";
import { changedPaths, changeName, pathOf, shortPath, toolDetailIsPath, toolNameOf } from "./tool-descriptors";
import type { ToolNode } from "./types";

export interface ToolFile {
    path: string;
    /** The text of the row's detail that is this file. */
    shown: string;
    /** What the detail says just before `shown`, when the same text could appear earlier. */
    lead?: string;
    /** The line the call names, for a Read or an Edit. */
    line?: number;
}

type Node = Pick<ToolNode, "tool" | "toolName" | "params" | "result" | "status" | "resultUnloaded">;

/** The first line the call covers, when it isn't the top of the file. */
function lineOf(node: Node): number | undefined {
    const range = fileRangeOf(node);
    if (!range || range.unit !== "lines" || range.empty || range.action === "write") return undefined;
    return range.start > 1 ? range.start : undefined;
}

export function toolFilesOf(node: Node): ToolFile[] {
    const params = (node.params ?? {}) as Record<string, any>;
    const name = toolNameOf(node);
    if (name === "Grep" || name === "grep") {
        const path = typeof params.path === "string" ? params.path : "";
        return path && params.pattern ? [{ path, shown: shortPath(path), lead: "in " }] : [];
    }
    if (name === "FileChange") {
        const paths = changedPaths(params);
        return paths.map((path) => ({ path, shown: changeName(path, paths.length) }));
    }
    if (!toolDetailIsPath(node)) return [];
    const path = pathOf(params);
    return typeof path === "string" && path ? [{ path, shown: path, line: lineOf(node) }] : [];
}
