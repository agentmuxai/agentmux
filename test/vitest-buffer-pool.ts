// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Node cuts small Buffers out of one shared 8 KB block. `@xterm/addon-unicode-graphemes` (0.4.0) decodes its 3 KB table with
 * `Buffer.from(…, "base64")` and reads the table's header through `.buffer`, which is that block and not the table: what it
 * finds is whatever a test's earlier code left at the block's start. Zeros there fail the import with "Data error", a small
 * number hangs it. With no shared block a Buffer owns its memory. The app is not affected: a browser has no Buffer.
 */
Buffer.poolSize = 0;
