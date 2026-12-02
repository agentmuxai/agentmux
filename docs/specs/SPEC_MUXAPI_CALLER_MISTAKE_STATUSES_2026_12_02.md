# Spec: the HTTP status of a caller's mistake in MuxAPI

**Status:** active — approved as a fix (statuses only), with a fifth kind added (409). Built in four PRs, one per family: memory and the 409 kind ship with this file; Global Memory (#8870) and skills with the sign-in notice (#8873) are merged; accounts with the account switch remain.
**Author:** Mirin@narko, 2026-12-02.

## 1. The problem

MuxAPI answers an error as `{"error": "<words>"}` under an HTTP status. Until recently the status was read out of the words: `FORBIDDEN` at the start meant 403, `not found` meant 404, four other phrases meant 400, and everything else was 500. So a mistake by the caller whose words matched none of those phrases was answered as a fault of the service.

The errors now say their kind in code (`server/api_error.rs`), and each of these was written down as it was: 43 places say `ApiError::internal(..)` for something that is not a fault of AgentMux, plus a few more that still pass a lower layer's words up. They are pinned by tests, so changing one is one line and its test line. This spec decides what each should be.

Why it matters: an agent reads `memory/diff failed: HTTP 500 Internal Server Error — ..` and concludes that AgentMux broke, so it retries the same call or reports a bug. `HTTP 400 Bad Request` tells it to change the request, `403` that it may not, `404` that what it named is not there.

## 2. The rule

One question per error, asked in this order:

1. **Did AgentMux fail** (the store, the file system, a state that should not exist)? **500.**
2. **Does the thing the caller named not exist**, as that kind of thing? **404.**
3. **Does it exist, but the caller may not do this to it through this call?** **403.**
4. **Is the request right, and only the present state stands in its way** (nothing the caller could write differently would help)? **409.**
5. **Otherwise the request cannot be served as it was written** (a missing or malformed argument, two arguments that do not go together): **400.**

The words do not change in this step: agents know them. Only the status does.

## 3. The decisions

Each table gives today's status and the recommended one. Where a second reading is defensible it is named.

### 3.1 Memory (`memory.*`)

| Error | Today | Recommended |
|---|---|---|
| `memory.<call>: filename must end with .md ..`, `.. must not contain path separators ..`, `.. must not be empty`, and the other filename checks | 500 | **400** |
| `memory.read: <file>: No such file or directory` (reading a file the agent does not have) | 500 | **404** |
| `memory.diff: from_version_id and to_version_id are versions of different files (..)` | 500 | **400** |
| `memory.diff: one or both versions do not belong to <agent>` | 500 | **403** |
| `memory.revert: version <id> does not belong to <agent>/<file>` | 500 | **403** (it is one message for another agent's version and for the agent's own version of another file; 403 is right for the first and acceptable for the second) |
| `memory.write: memory: agent <name> has no local row and no spawn on record, so its memory directory can't be verified for a write` | 500 | **409**: nothing in the request is wrong and the agent cannot fix it by asking differently; it clears at the agent's next launch |

The second row is the one agents meet most: asking for a memory file that is not there answers 500 today.

### 3.2 Global Memory (`globalmemory.*`)

| Error | Today | Recommended |
|---|---|---|
| `globalmemory.write: name is required` | 500 | **400** |
| `globalmemory: reach must be "fleet" or "machine", not ..` | 500 | **400** |
| `cannot modify` / `cannot read` / `cannot remove` / `cannot <verb> a system Global Memory entry through this API`, and `a system Global Memory entry stays on this machine ..` | 500 | **403** |
| `cannot mutate the blank Bundle singleton`, `cannot <verb> the blank Bundle singleton` | 500 | **403** |
| `<id> is not a Global Memory entry` (read, reach, remove, history, diff, revert), and the write form that adds `this API cannot adopt an unrelated bundle ..` | 500 | **404**: the caller named a Global Memory entry and there is none with that id. Other reading: 403, because a bundle of another kind has the id. 404 is recommended so that an id nobody has and an id something else has answer alike. |
| `globalmemory.diff: one or both versions do not belong to <id>`, `globalmemory.revert: version <v> does not belong to <id>` | 500 | **400**: every agent may read every entry, so this is two arguments that do not go together, not a refusal |
| `globalmemory.revert: no version was recorded (unexpected: entry is not global)` | 500 | **stays 500**: a state that should not exist |

### 3.3 Skills (`POST /api/v1/agent/skill`)

| Error | Today | Recommended |
|---|---|---|
| `skill: skill_id is required`, `skill: name is required`, `skill: unknown action ..` | 500 | **400** |
| `skill: no skill <id>` | 500 | **404** |
| `skill: <name> has no files beside its text`, `skill: <name> has no file ".."; it has: ..` | 500 | **404** |
| `skill: <name> is not a computer-use skill` (a test record for a plain skill) | 500 | **400** |
| The other checks of a test record: `record needs ..`, `the installed version of .. is ..`, platform, result, route, evidence, date, `.. is too long` | 500 | **400** |

### 3.4 Accounts and sign-in

| Error | Today | Recommended |
|---|---|---|
| `no account named "<name>"; Identity with action "accounts" lists them` | 500 | **404** |
| `"<name>" names more than one account; use its id` | 500 | **400** |
| `not a <provider> sign-in link` | 500 | **400** |

The account switch (`Identity` with action `switch`; its engine has an error type of its own, and one `match` gives each reason its status):

| Error | Today | Recommended |
|---|---|---|
| `agent.account.switch: say which agent` | 500 | **400** |
| `agent.account.switch: unknown agent ..`, `agent.account.switch: no such agent` | 500 | **404** |
| `agent.account.switch: more than one agent is named ..; use its agent_id` | 500 | **400** |
| `UNKNOWN_ACCOUNT: ..` | 500 | **404** |
| `AMBIGUOUS_ACCOUNT: ..` | 500 | **400** |
| `NO_ACCOUNT_WITH_QUOTA: ..` | 500 | **409**: the request is right; no account can take it now |
| `ACCOUNT_CANT_RUN: ..` (not signed in, a rejected key, an agent on a model route) | 500 | **409** |
| `agent.account.switch: an API key is chosen from a Claude agent's own account menu` | 500 | **400** |
| The store, a restart that failed, anything passed up from below | 500 | stays 500 |

### 3.5 Bundles

| Error | Today | Recommended |
|---|---|---|
| `bundle.self.get: blank singleton not found` | 404 | **500**: the store is missing a row it always has; the caller named nothing |
| `bundle.self.get: blank singleton row missing` | 500 | stays 500 |

## 4. Who reads these statuses

Checked in the code on main:

- **The MCP tools** are the only callers of these routes. Memory, Global Memory, the account calls and presets go through the one client (`tools/srv_calls.rs`): it prints the status in the failure text and acts on none of them. The Skills tool uses the longer wording (`describe_http_error`): it also prints the status, and adds a hint only for 401 and 503.
- **The page** does not call these routes.
- **Session start** uses other memory routes, not changed here.

So the only thing that changes for anyone is the status an agent reads in the failure text.

Nothing in the service counts or alerts on the 5xx answers of its own routes (looked for at build time), so no counter moves.

## 5. Decided on the way

- **A fifth kind: 409.** A few errors are neither a fault of AgentMux nor a wrong request: the memory write for an agent whose directory cannot be verified yet (3.1), and, in the account switch, an account that cannot run or a provider with no quota left (3.4). They are "right request, wrong moment", which HTTP answers with 409. The error type gets a fifth kind for them (`ErrorKind::Conflict`).
- **The words.** A refusal conventionally begins `FORBIDDEN:` and these do not. Adding the prefix would change words agents read; it is not done.

## 6. Tests

Each family already has a test file that makes every one of these errors through its own call and compares the status and the exact words (`app_api/tests/{memory,global_memory,owner,accounts}_error_kind_tests.rs`, `tests/http_skill_error_tests.rs`). A change is the kind in code and the status in that test, in one commit, with the words untouched.

Two things the build adds:

- A test for each error that has none yet because it could not be told apart before: the filename checks on every memory call, and a read of a missing file.
- `tests/api_error_status_tests.rs` keeps the status that the *words alone* would give. Rows for messages whose kind is now given in code move out of it (their family test pins them), so the table again lists only the messages still read by their words.

## 7. Build size

One PR per family, in this order: memory (with the two that need a small code change: the filename checks and the missing file, and with the new kind), Global Memory, skills with the sign-in notice (they share a test file), accounts with the account switch and the bundle line. Four small PRs; no route, tool schema or message changes.
