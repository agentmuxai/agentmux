// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a move of an agent to another computer needs below the operations themselves (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER
//! sections 5 and 6, step D of the build): the sealed stream of 256 KiB chunks, and the destination's staging area that
//! holds them until the whole archive is verified, and the two signed statements that start a move.

pub mod seal;
pub mod staging;
pub mod handover;
pub mod signed;
