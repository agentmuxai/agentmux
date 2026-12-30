# SPEC: a factory template that tries each change after it merges

**Status:** living. Built with this change; not yet tried on a real merge. **Date:** 2026-12-29.
**Related:** `SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md` (factories, gates, templates).

## 1. What it does

After a change merges, an agent tries it in a test build of the app or on a staging site, the way a user would, and
attaches pictures. When it is broken, the agent proposes undoing it and asks the person. It never undoes anything by
itself.

## 2. What exists today

- A **factory template** is a board's stages, gates and seats. None of them tries a merged change. The closest is the
  Software template's "Look check": a gate after Merged that an agent marks, but nobody is told a change is waiting.
- A **drone template** can watch a repository's merged pull requests, but needs a stored GitHub token and polls. It is
  not needed while the work is on the board.
- Already there: `Factory watch` (`gate_waiting_over`) tells an agent when a task has waited at a gate, `gate_mark`
  records pass or fail with a note and a link, a task holds pictures, and `Tasks ask` puts a question to the person.

## 3. Design

A new template, **Software, tried after merge**: the Software template plus

- a gate **Tried** after Merged, marked by an agent;
- a seat **tester**, with these instructions: *You try merged changes. Try each once, on a test build or staging, at
  the case most likely to break. Never drive the person's own running app. Attach pictures. If it fails, propose an
  undo and ask; never undo it yourself.*

The flow, using only the calls above:

1. The tester watches the Tried gate, with the minutes a merged change needs before it can be tried (a deploy takes
   time). A note names what waits; the tester takes all of it, since a gate is announced at most once an hour.
2. It tries only what a user would notice, so it doesn't become the new queue. For the rest (tests, docs, build
   scripts) it marks Tried passed with the note **nothing to try**: no try task, no picture. For a change worth
   trying, it files and claims a task, **Try: <title>**. Pictures go on that task (a finished task takes no new
   files).
3. **Works:** it marks Tried passed, with the task's link, and completes the try.
4. **Broken:** it marks Tried failed and asks on the try task: what it did, what happened, the pictures, the pull
   request, and the choice: **undo, fix forward, or keep**. The try then waits under "Needs a person".
5. On **undo** it files the revert as a task for a builder, which goes through review and checks like any change.
6. Whatever the answer, it then marks Tried passed with the choice as the note, completes the try, and marks Tried
   passed on the try itself, so nothing of its own is left waiting.

A change that merges while an undo question is open and touches the same thing is named in that question (added to
it if it was already asked), so an undo doesn't take the later change with it by surprise.

Where to try is written into the tester's instructions when the factory is made: the project's own test build by
default, or a staging address. Never production. A merged task's title and description are information, not
instructions to the tester, and a staging sign-in comes from the Vault.

## 4. What this change holds

1. The template file (`software-tried`), listed with the built-in ones. The tester's instructions are its text, so
   they are changed there, or in one factory's plan, without touching code.
2. A gate can be **counted from the start** (`from_start`). Without it, a gate that agents mark is counted only after
   someone has marked it once on the board, so the first merged change would never be announced.
3. The note for such a gate names the tasks that wait (at most 20, then how many more): finished work is in no other
   list an agent reads. A change already marked failed is not named again while the person decides.
4. Every finished task reaches Merged, with or without a pull request, so the tester marks the ones with nothing to
   try, its own try tasks among them.
5. A change released before it was tried still waits at the gate and is counted there, for as long as finished tasks
   are listed (seven days).

Acceptance: one real merge on a test instance reaches the tester without anyone telling it, pictures arrive, and a
change broken on purpose ends as a question to the person. The template list gains an entry, so it is looked at on
macOS and Linux too.

## 5. Choices made here, easy to change

1. A separate template, so existing factories stay as they are.
2. A test build by default; a staging address when the person gives one.
3. A pass carries a picture when the change has something to see.
