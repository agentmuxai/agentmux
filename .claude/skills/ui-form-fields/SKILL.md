---
name: ui-form-fields
description: Use when adding or changing a form field in the AgentMux UI (a text box, a number, a select, a switch with a label and an explanation), in Settings, Connectors, the Vault, agent and account forms, the Kanban, widget forms or panels. Forms are compact: a text field's short heading is its ghost text, the explanation is an instant hover (and a small info mark for a finger), errors stay inline.
---

# Forms are compact: the heading is the ghost text, the explanation is a hover

The rule (the operator's, 2026-12-05): forms are efficient with space. A field's short heading becomes the ghost text inside the field instead of a label row above it, and the longer explanation becomes a hover that opens at once, so the form stays compact. Use one component for it: `Field` with `layout="compact"` (`frontend/app/element/ui/Field.tsx`), and the controls from `frontend/app/element/ui/` inside it.

## New forms

- **Wrap every field in `<Field label="Short heading" description="The longer explanation" layout="compact">`.** The label is plain text and short (a word or three); what it does or why goes in `description`. Don't write a label row or a `<label>` by hand.
- **A text control (`TextInput`, `TextArea`) shows the heading as its ghost text.** It tells the Field it will, and the Field hides its label row. A control that cannot show ghost text (a `Switch`, a `Select`, a `SegmentedControl`) keeps the heading beside it on the same line, and its explanation is still the hover. A `NumberInput` keeps its heading too: it always holds a value, so ghost text would never show.
- **Don't set `placeholder` yourself on a field in a compact Field**, unless it is an example value (`host:port`): a control with its own placeholder keeps its heading visible beside it.
- **The explanation is an instant hover** (`Tooltip` with `immediate`): on the row, while a control in it has focus (by keyboard or click: a text box's tip names its heading once it is filled), and by tapping the small `i` mark (Settings rows put it right after the heading; other compact forms at the row's end, for a finger). Write it so it reads in one glance, two sentences at most.
- **Once a field has a value and its ghost text is gone, the hover leads with the heading.** That is the one pattern for finding a filled field's name: hover it or focus it. Don't add a floating label or a second pattern.
- **Errors stay inline.** `error="…"` shows under the field in the error colour and marks the control invalid. Never put an error only in a hover. A `hint` (a short note on the value) also stays inline.

## What stays, so nothing is lost

- **The control keeps an accessible name:** the heading is its label (hidden, not removed), so `getByLabelText("Heading")` finds it and a screen reader reads it. The explanation is the control's `aria-describedby`, also hidden from the eye, so a screen reader needs no hover. The `i` mark is hidden from a screen reader and is not a tab stop.
- **Ghost text is the theme's muted text colour at full strength** (`--ghost-text-color` is `--secondary-text-color`), not a dimmed placeholder. `frontend/app/element/ui/field-ghost-contrast.test.ts` holds every bundled theme to 4.5:1 on the window and on a panel; a new palette (the Omarchy ones) is checked the moment its theme file is added. A theme under it changes its `--secondary-text-color`.
- **Touch:** a tap on the `i` mark opens the explanation and a second tap closes it; focus leaving the row closes it too.

## Existing forms

- Settings converts through `SettingRow` (`frontend/app/view/settings/settings-controls.tsx`), which builds its `Field` compact unless the row is `stacked`.
- Any other form converts by changing its `Field` to `layout="compact"` (and giving its text controls no label of their own). Convert by area, a few PRs, not in one sweep; each PR says which forms moved.
- `layout="stacked"` (a wide control under its label, such as a text area or a list editor) is left alone until its area is converted: say in the PR what it was.
- Don't convert a field that has no short heading (a sentence used as a label): shorten the heading first, and move the sentence to `description`.

## Not for

A search box or a filter (it has no heading, only ghost text of its own: `FilterInput`) and the command palette.
