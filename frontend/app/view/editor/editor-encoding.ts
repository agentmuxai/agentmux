// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tab's text encoding (SPEC_EDITOR_FILE_ENCODINGS): taken from the read, given back on save, so a file keeps its own. */

import type { CommandReadEditorFileResult } from "@/app/store/rpc-api";

export interface TabEncoding {
    encoding: string;
    bom: string;
    lineEnding: string;
    /** Decoded with U+FFFD replacements (likely the wrong encoding): a save would write them over the original bytes, so it is refused. */
    hadDecodeErrors: boolean;
}

/** What a read says of the encoding. Missing fields default to UTF-8 (back-compat). */
export function encodingRead(result: CommandReadEditorFileResult): TabEncoding {
    return {
        encoding: result.encoding ?? "UTF-8",
        bom: result.bom ?? "none",
        lineEnding: result.line_ending ?? "lf",
        hadDecodeErrors: result.had_decode_errors ?? false,
    };
}

/** The fields a write carries. None (srv's UTF-8 default) when the encoding is unknown. */
export function encodingToWrite(e: TabEncoding | undefined): { encoding?: string; bom?: string; line_ending?: string } {
    return e ? { encoding: e.encoding, bom: e.bom, line_ending: e.lineEnding } : {};
}
