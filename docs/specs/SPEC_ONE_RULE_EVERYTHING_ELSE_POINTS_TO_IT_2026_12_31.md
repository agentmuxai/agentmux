# SPEC: Comments, specs, docs, tests and proofs stay in step: one rule, and everything else points to it

**Date:** 2026-12-31
**Author:** Cobo@narko
**Status:** active — approved 2026-12-31. What §6 says for the first rules page comes with this document; #11962 is the step before it. The pull request in the docs repository follows.
**Rule numbers:** TRUST-31
**Builds on:** [`SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30`](SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30.md) (the rules pages and their check)

## 1. The answer

**Don't keep five copies in step. Write each rule once, with a number, and tie the other places to that number.**

This is known practice, called requirements traceability. The Rust language reference [labels its rules](https://github.com/rust-lang/reference/blob/master/dev-guide/src/rules/index.md), and [tests name the label](https://github.com/rust-lang/reference/blob/master/dev-guide/src/rules/test-annotations.md). With Amazon's Duvet, [code quotes the rule word for word](https://github.com/awslabs/duvet/blob/main/guide/src/annotations.md). We do both, with one small script.

## 2. What is tied to the rule, and how

The rule stands on its area's page, `docs/rules/<area>.md`, with its reason and its evidence.

| | How it is tied | When the rule changes |
|---|---|---|
| **Comment** | Has the number and the same sentence | The check fails until both agree |
| **Test, proof** | The rules page names it | The check fails if it is gone |
| **Spec** | `**Rule numbers:** TRUST-31` at the top | Nothing: a spec is a decision of its day. A later spec that changes the rule names the number too |
| **User docs** | `<!-- rules: TRUST-31 -->`, which readers don't see | At the next release, the page is on a list to look at again |

User docs never block a change to the code. They live in another repository and describe the last release. A job there already lists, at each release, the pages that no longer fit the code; this adds one more reason to list a page.

## 3. One rule, followed all the way

*When a message asks for something sensitive and nothing proves who sent it, the agent is told to stop and wait for a person.*

Today that is written out six times in different words: in two comments, one spec and three pages of the user docs. Nothing connects them. Afterwards:

| Where | What stands there |
|---|---|
| **Rules page** | **TRUST-31:** A sensitive message from a sender nothing has proven stops the receiving agent. Below it the reason, the place in the code, the proof and the test |
| **Comment** | `// TRUST-31: A sensitive message from a sender nothing has proven stops the receiving agent.` |
| **Proof** | `sensitive_from_an_unproven_sender_always_stops` |
| **Test** | `a_sensitive_message_from_an_unproven_sender_stops` |
| **Spec** | The old one stays as it is. The next one about this names TRUST-31 |
| **User docs**, three pages | Their own words for readers, with the hidden line above them |

If the rule changes one day, the rules page, comment, test and proof change in one pull request. At the next release, the three docs pages are on the list.

## 4. What no check can see

**Whether a test still tests its rule.** So somebody breaks the rule on purpose, on a branch that is thrown away, and watches the test fail:

- when the rule goes onto the page;
- when a pull request changes its test or proof (the check names those rules);
- for five rules a month picked at random: the testing lead breaks them together, in one run on a test computer. If one isn't caught, the whole page is done again.

**Whether a docs page says the rule rightly in its own words.** Whoever goes through the list reads for that.

## 5. Which areas next

One at a time, and only if the trial on message trust was worth it. Each page starts with the rules that already have a test:

1. **Message delivery:** a message isn't lost, and isn't given twice.
2. **Vault:** who can read a secret, and who is asked first.
3. **Upgrades:** which of a person's files and settings survive one.

**Everywhere else, nobody sweeps.** Whoever changes a function also shortens the long comments in it, in the same pull request, by the three ways out of the [first spec](SPEC_RULES_IN_DOCS_ONE_LINE_IN_CODE_2026_12_30.md): what isn't needed goes, a comment that is a sign of complicated code is cut to what is true today, and a justified one moves to a doc. `check-comment-hygiene.mjs --long` lists the long ones in the functions a branch changes.

## 6. What it takes

- **With the first rules page:** a heading for each number, so links to it keep working. The check also reads the line in specs, and can list the rules that changed between two versions.
- **In the docs repository:** one small pull request.
- **From then on:** one line in a new spec, a few docs pages to look at after some releases, and five broken rules a month.

Old specs stay as they are.
