// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Unit tests for the `bundle.*` MuxAPI handlers, one file per former
//! inline `mod *_tests` block. Each file opens with `use super::super::*;`
//! — the `bundle` module itself — so it sees exactly what the inline
//! module used to see via `use super::*;`, private items included.

mod import_commit_response;
mod import_handler;
mod import_preview_commit;
mod import_preview_sections;
mod export_import_for_agent;
mod wire_shapes;
