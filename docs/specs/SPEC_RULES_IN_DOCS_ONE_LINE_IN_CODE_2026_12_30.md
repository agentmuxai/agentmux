# SPEC: A rule lives in a doc with its test, and the code has one line for it

**Date:** 2026-12-30
**Author:** Cobo
**Status:** active — approved 2026-12-31. The check and the page for message trust come with this document. Comments that are not needed at all: #11962. The comments of the trial (§4, second pull request) are not shortened yet.
**Rule numbers:** TRUST-1 to TRUST-44
**Baseline:** `main` @ `9f468837ec`
**Builds on:** [`SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30`](SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30.md) and "Comments" in [`CONTRIBUTING.md`](../../CONTRIBUTING.md). The length limit for new comments is a separate change.

## 1. The problem, and what we do about it

Long comments cost everyone who opens the file, and nobody checks what they say. Two of the 20 worst contradict themselves or the code they stand on.

A long comment is one of three things, and each has its own way out:

| It is | Way out |
|---|---|
| **Not needed:** history, or what the code, a test or another comment already says | It goes. |
| **A sign that the code should be simpler** | Shorten the comment to what is true today. List the code change; it is separate work with its own tests, never part of a comment pull request. |
| **Justified** | A rule moves to the area's rules page (§2). A long reason moves to a doc. The code keeps one line for each. |

**A short reason stays where it is.** Why something is *not* done, or a quirk of a platform, stays in the code in about three lines: the constraint, and what breaks without it. Only when that is not enough does it move to a doc.

**Rules pages alone don't solve this.** In the message trust files, the area whose rules are best worked out, 79 comments are over 500 characters. Only 18 of them, a third of their text, are about a trust rule. The others are reasons, history and explanations of an interface.

## 2. The rules page and the line in the code

One page for each area: `docs/rules/<area>.md`. Each rule has a heading of its own with its number alone, so a link to it keeps working, and:

- **the number** with the area's name, such as `TRUST-11`. It is never given to another rule. A rule that no longer holds moves to a list of retired numbers at the end of the page;
- **one sentence**, at most 160 characters, that is either true or false;
- **the reason**, and what breaks without it;
- **the place** in the code that enforces it, as file and function;
- **the evidence:** the test or proof that fails when the rule is broken.

The code has the number and the same sentence, word for word:

```rust
// TRUST-11: A local network signature holds only for the receiver it was made for.
```

So a reader knows the rule without opening the page, and opens it only for the reason. A second place that depends on the rule names the number alone: `// See TRUST-11.`

**A rule gets onto the page only together with its evidence.** Until it has some, its comment stays in the code.

## 3. The check

`scripts/check-rules.mjs` reads text only, compiles nothing, and runs beside the comment check in CI. It fails when:

1. a comment names a number that is on no page, or is retired;
2. the sentence in the code differs from the one on the page. So whoever changes a rule is shown every place that states it;
3. the place named on the page doesn't exist, or doesn't carry the rule's line;
4. the named test or proof doesn't exist in the named file;
5. a number is on the page twice, or in the retired list as well;
6. an area that has rules has no page any more.

**A rule that changes on purpose changes in one pull request:** the page, its line in the code and its test together, so the check never blocks half a change.

**What it can't see:** whether a test still tests its rule. That takes a person or an agent who breaks the rule and watches the test fail. Nor can it see whether the sentence is the whole truth: that takes a reading of every path to the same result, for a way round the rule or an exception. Both are done once, when the rule goes onto the page.

It also reads the line `**Rule numbers:** TRUST-11` in the first lines of a spec, and names the rules whose test or proof a change touches.

Three tests for it at least: a page and code that agree pass; a changed sentence fails; a deleted test function fails.

## 4. The trial: message trust

**Files:** `crates/srv-core/src/backend/reactive`, without tests. 13,119 lines, 3,415 of them comments with 224,592 characters.

1. **First pull request:** the check, and `docs/rules/message-trust.md`.
2. **Second pull request:** only comments, for the 79 that are over 500 characters. `check-comment-hygiene.mjs --code-equal` must pass, so the code stays the same.
   - Its text lists for each comment what became of it: moved to a rule or a doc, already said elsewhere (where), history, or kept.
   - **Someone who didn't write it checks that list against the old text.** `--code-equal` shows that no code changed. It can't show that a warning was lost.
3. **Then stop.** The result is measured and shown before any other area begins.

Two examples of what it will find: one rule, that a sender can't set the result of its own check, is explained four times in one file, with 5,376 characters. And the longest comment, 7,169 characters, stands on a function that only tests use.

## 5. What it saves, and what it costs

| | Characters | Share of the folder's comments |
|---|---|---|
| The 79 long comments today | 77,010 | 34 % |
| The same at about three lines each | about 26,000 | 12 % |
| **Saved, at best** | **about 51,000** | **about 23 %** |

That is an estimate. The pass over five files in November saved 18 %, where 35 to 50 % had been expected. The trial replaces the estimate with a count, and also says how many of the 79 went each way.

**The cost:** two pull requests, a second reader for 79 comments, and from then on one more line to keep right for each rule. Text on a page is not read each time the file is opened, but it is still text to maintain.

**It was worth it if** at least 15 % of the folder's comment text is gone, the second reader found no lost warning, and no later change in the folder had to bring a comment back within two weeks. If not, the check and the page stay, and no other area is shortened this way.

## 6. Not part of this

- The length limit for new comments.
- Any change to code, also where a comment shows that it should be simpler.
- A sweep over the whole repository. A comment that was shortened wrongly is worse than a long one.
