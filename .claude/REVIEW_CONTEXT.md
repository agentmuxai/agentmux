# Review context

This file is project context for code review. It is not an agent startup
instructions file. Review the diff against rules a reviewer can check; the
linked skills and scripts hold the full detail. A rule here never overrides a
test or gate: if the two disagree, report the disagreement.

## Changesets and versions

- Every feature or fix PR adds one unique `.changesets/<timestamp>-<slug>-<rand>.md`
  with `type: patch|minor|major` and a one-line summary. The release workflow
  consumes these files, so a missing one loses the change from the release.
- Do not bump `package.json`, `Cargo.toml`, `Cargo.lock`, `package-lock.json`
  or `VERSION_HISTORY.md` in a feature PR. A dedicated release PR owns every
  version file; parallel feature bumps only create conflicts and downgrades.
- A change that genuinely needs no release entry uses the `no-changeset` label;
  dependency-bot and release PRs are exempt. Do not add the label to dodge a
  required changeset.

## UI shape

- A plain confirmation, prompt or approval is a panel inside the element that
  asked (pane, popover, row, menu or card). A window or tab modal is only for a
  question about a whole window or tab; a pane modal is for a multi-step flow
  such as a sign-in code. A modal over the window hides the context the person
  needs and is not the design for a yes/no answer.
- Keep the confirmation when moving it, and reuse `ConfirmPanel` (or `CardGrid`
  for a card) rather than building another one. Do not convert or remove
  existing pane modals in a sweep; those are decided one at a time.
- New and converted forms use `Field` with `layout="compact"` and the controls
  in `frontend/app/element/ui/`: a short heading as ghost text, the explanation
  in the instant hover, and errors inline. Hand-rolled label rows, placeholder
  text used as a heading, or hover-only errors make forms inconsistent and
  inaccessible.
- A visual change (icons, colours, theme tokens, layout, menus, panels, zoom,
  fonts, motion) names the macOS and Linux look checks and the commit they ran
  on in the PR. If a platform could not be checked, the PR says so rather than
  implying it passed. A logic-only change with no visible difference is exempt.

## Text and internationalization

- User-facing strings go through `t("...")` / `<Rich k="..." />` and the English
  dictionary in `frontend/app/i18n/locales/en.json`. Hard-coded visible text
  cannot be translated; `literal-ratchet.test.ts` and `key-usage.test.ts` guard
  the main cases.
- A table built once at module level uses a `labelKey` or a reactive getter, not
  a frozen English label. Do not expand the literal baselines to make new
  hard-coded text pass; add a key instead.

## Container and agent boundaries

- Design for container agents first. A feature is available to them unless it
  directly writes or executes on the host; a refusal must name that host reason
  and say what to do instead, never just "not available in a container".
- Credentials are brokered per use and never written into a container. A
  container browser uses its own profile or incognito, never a person's
  personal sign-ins unless the person shares them.
- Do not add a new "operator only" gate. Agents may perform the action; record
  it as the agent, and never forge or invent the operator's words. If a
  capability is missing, add an agent API rather than a human-only workaround.
  Approvals that belong to a person stay a person's act wherever they move.
- Never work around a denied permission with another credential or account.
  Use the provided escalation path with a reason, or ask; no PATs, static cloud
  keys, borrowed logins, or skipped verification.

## Public-repository hygiene

- This is a public repository. Never publish private-repository content or
  identifiers, secret-store details, credential values, cloud account IDs,
  ARNs, internal routing or verification design, incident data, real host or
  home-directory names, or agent/operator names. This applies to code, tests,
  fixtures, PR text, commit messages, review comments and changesets.
- Specs and reports restate requirements in their own words. Do not include
  verbatim operator quotes or real incident details; keep those in the private
  task or document. Read the whole diff as an outsider before pushing.
- New documents are named in the commit message or an added changeset so the
  publish guard can tell them apart from accidental notes.

## Tests, size and comments

- Put tests next to the change: a frontend `*.test.ts(x)` beside its module,
  and Rust unit tests in the module or a sibling `_tests.rs` file. Run the
  touched tests from the repo root; a change that deletes or weakens a test to
  pass is a finding.
- Source files stay at or below the 1500-line ratchet
  (`scripts/check-file-sizes.mjs`). Move an inline `#[cfg(test)]` module to a
  sibling `_tests.rs` before crossing it; never add or raise a baseline entry
  without a stated reason.
- Added comments explain the code, not the review history. No severity tags
  beside PR numbers, "round N", or review-bot narration; `(#NNNN)` is the whole
  citation. Do not leave comments pointing at files the PR removes or renames.
- A new or lengthened comment block stays within 7 lines and 700 characters
  (14 and 1,400 at the top of a file), doc comments included. Ask for clearer
  code first, then a doc under `docs/` with a one-line link; never ask for a
  longer comment.

## Docs and names

- A spec, design or report written ahead of code stays uncommitted until its
  implementing PR; do not open a docs-only PR for it. Internal RCAs, reports
  and infrastructure analysis go in the private documentation repo.
- User docs describe the current release only (alpha): remove renamed or
  retired behaviour rather than accumulating a compatibility history.
- Product names: **AgentMux** for the desktop app, **AgentMux Cloud** for the
  web services, **AgentMux Web** for the browser frontend, **AgentMux Mobile**
  for the device app, and **AgentMux Corp** for the company (no period and no
  "Inc."). Do not invent alternate product names.

## PRs and review

- Branch from current `main`; never push directly to `main` or force-push over
  someone's work. PR titles carry the `<name>@<host>: ` prefix; agent work ends
  with the visible `Agent: <name>@<host>` line and the agent id marker. No AI
  attribution or `Co-Authored-By` trailers.
- Merge only on muxreview approval for the current head with required checks
  green. A new commit resets approval; stale notices and approvals for a
  superseded head are not merge evidence.
- Internal follow-ups and review findings are tracked in the project task
  queue, not as GitHub issues. Public issues are for outside users and
  automation.
