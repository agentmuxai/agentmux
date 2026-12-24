// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a browser pane's page holds that sleeping it would lose (`hibernation.rs`): media playing, and text
// typed into the main frame's fields. A text field or textarea whose value differs from its default counts.
// Checkboxes, radio buttons and selects don't: pages set them from script (Wikipedia ticks its theme and width
// radios on load), and losing one is a click, not lost writing. A focused, non-empty rich-text editor counts:
// its default isn't recorded anywhere a check can read.
//
// `typed`: the person has typed into this document since it loaded (the host saw the keys). A page that keeps
// its fields in step with its own state moves each default along with what is typed, so then the default says
// nothing, and any text left in a field or an editor counts.
(typed) => {
  const media = [...document.querySelectorAll("video, audio")].some(
    (m) => !m.paused && !m.ended && m.readyState > 2
  );
  const notText = new Set(["hidden", "checkbox", "radio", "button", "submit", "reset", "image", "file", "range", "color"]);
  const writable = [...document.querySelectorAll("input, textarea")].filter(
    (el) => !el.disabled && !el.readOnly && !notText.has(el.type) && typeof el.value === "string"
  );
  const hasText = (el) => !!(el && (el.textContent || "").trim());
  let edited = writable.some((el) => el.value !== el.defaultValue);
  const active = document.activeElement;
  if (!edited && active && active.isContentEditable && hasText(active)) edited = true;
  if (!edited && typed) {
    const editors = [...document.querySelectorAll("[contenteditable]:not([contenteditable='false'])")];
    edited = writable.some((el) => el.value !== "") || editors.some(hasText);
  }
  // Chrome shows "Leave site?" only to a page its person has interacted with.
  const activated = navigator.userActivation ? navigator.userActivation.hasBeenActive : true;
  return { media, edited, activated };
}
