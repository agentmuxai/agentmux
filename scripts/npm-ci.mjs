#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// `npm ci` for `task init` and `task dev`, except when `node_modules` is a symlink or junction (the reason is in
// npm-ci-lib.mjs). No entry-point check here on purpose: see the note there.

import { run } from "./npm-ci-lib.mjs";

process.exit(run());
