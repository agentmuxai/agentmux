// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which option `select` takes in a custom combobox it has typed into: the index of the label that is the
// text, else of the only label that contains it, else -1. A filtered list often puts a longer name first
// ("Arkansas" for "Kansas"), so being first says nothing. combobox.rs splices this file into its option
// search, so it must stay one function expression; typed_choice.test.mjs runs the same text.
function (labels, want) {
  const w = String(want).trim().toLowerCase();
  if (!w) return -1;
  const names = labels.map((l) => l.toLowerCase());
  const exact = names.indexOf(w);
  if (exact >= 0) return exact;
  const near = names.flatMap((l, i) => (l.includes(w) ? [i] : []));
  return near.length === 1 ? near[0] : -1;
}
