// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the palette's timing line says about the list it timed: how many entries it lists and how many matched the last
// character typed. Written by the palette as it builds its list, read by the line after the frame is drawn. No
// dependencies, so the open path can read it without loading the palette.

export const paletteStats = { items: 0, matches: 0 };
