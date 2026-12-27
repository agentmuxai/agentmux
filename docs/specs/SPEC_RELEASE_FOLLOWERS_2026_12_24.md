# Spec: what follows a release by itself

**Date:** 2026-12-24
**Status:** active. The website demo part was approved on 2026-12-26, and question 1 is answered yes for the demo. This repository's side of
it (the advisory report of the demo's version, and a demo job that cannot redden a release) is built on the demo job from #10902; the
website's own side is built in its repository. AgentMux Web and AgentMux Away are still for approval.

## Requirement

When a release becomes public, the website's live demo, AgentMux Web and AgentMux Away stay current without a person
remembering to do it. Each has its own pipeline, which can also be run alone. A problem in any of them never stops,
delays or fails the app's release. One that fails keeps serving its last good version, is tried again, and tells its
owner.

## Today

| What | Follows a release by itself? | What still takes a hand |
|---|---|---|
| Website: version and download links | yes | |
| Website: live demo | **no** | which demo the site shows is chosen by hand |
| AgentMux Web | **no** | updating it is started by hand; production is a person's decision |
| AgentMux Away | not tied to releases | |
| Homebrew, Linux package repositories, container image tags, Microsoft Store submission | yes | |
| Documentation | partly | the pages deploy by themselves; the API reference moves by a pull request someone opens |
| WinGet, AUR | switched off | |
| AgentMux Mobile | has its own releases | not part of an app release |

## Guarantees

Each is something a test or a check can fail on.

1. **The release never waits on a follower.** A follower starts after the release is public. The one file built for a
   follower inside the release run (the demo bundle) may be missing: the release goes out without it, and the run
   still ends green, with a warning that names what is missing.
2. **A follower pulls.** It compares the newest public release with what it serves and moves forward when it is
   behind. A message from the release run only makes this happen sooner, so a message that is lost or refused mends
   itself on the next look.
3. **Never backwards by itself.** A follower only moves to a newer version. Going back is a person's decision.
4. **Checked before it is shown.** What a follower serves is verified against the signed release and then checked by
   running it.
5. **The last good version stays** when anything fails, including the check after switching.
6. **One update at a time, always to the newest.** Two releases close together end at the newer one. A follower still
   busy with the older one finishes or gives up, then looks again.
7. **Each follower has a hold switch** that pauses it without touching the release run or the other followers.
8. **Each follower reports** which version it serves, and since when it has been behind.
9. **The watching does not depend on the follower.** A follower that can no longer run at all (an expired credential,
   a paused schedule) is noticed the same day by something else.

## The followers

### Website demo

The demo's story and look change only through a pull request whose pictures the operator has seen. What goes live by
itself is that reviewed demo, never a new story.

1. The demo bundle is part of the release's signed manifest (already so).
2. The website takes it from the newest release, verifies it against that manifest, and runs the demo's tour on that
   exact file. The still picture is taken from the same run, so the demo, the picture and the version agree.
3. It switches, then checks the live page. If that check fails, the previous demo comes back.
4. A page opened before the switch keeps working afterwards.
5. **A release with no demo** keeps the previous demo, and the report says how many releases old it is. A demo is not
   repaired into a published release (a published release takes no new files); the next release carries it. A second
   way of publishing and signing demos is deliberately not proposed.

### AgentMux Web

- Its test environment follows each release by itself.
- **Production moves only on a person's word**, after the test environment has passed its checks.
- A running workspace is never replaced or restarted for an update; it updates at its next start. A workspace that is
  behind says so, and says how to update.
- A page that no longer matches its workspace says so instead of failing in unexplained ways.
- Some updates cannot be undone once a person's data has been opened by the newer version. For those, "stop" means:
  do not promote; after promotion, fix forward with a newer release.

### AgentMux Away

Away does not follow releases: the page and a person's desktop app will differ by several releases in both directions.
What it needs is a compatibility rule:

- both sides state a protocol version;
- a page and any app released in the previous 30 days work together;
- outside that, the page says which side to update.

## Edge cases

| Case | What happens |
|---|---|
| A release is held or its run fails | Nothing is public, so no follower moves. |
| A newer release arrives within the hour | Followers aim at the newest when they next look. The older one may be skipped. |
| A follower is still updating when the next release publishes | It finishes or gives up, then moves to the newest. |
| A release turns out bad | Followers can be held. It is put on each follower's skip list and fixed by a newer release. |
| A follower fails every time | It keeps the last good version and stays listed as behind until its owner fixes it. |
| The release run could not tell a follower | The follower finds the release on its next look. |
| A visitor or a page holds an old copy | It keeps working (demo), or says to reload or restart (AgentMux Web). |

## Changes in this repository

Already done, in its own pull request after the current release: a demo bundle that does not build, or a refused
website token, no longer stops a release or the jobs after it, and the automatic retry leaves a published release
alone.

To build from this spec (built here for the website demo: the site states the version it serves as `demo.version` in its `release.json`):

| Change | Test |
|---|---|
| A failed demo build leaves the release run green, with a warning. | The workflow test fails if the demo job can turn the run red. |
| The channel check and the release watcher report the demo's version as **advisory**: listed, never failing the run. The website publishes the version of the demo it serves. | Channel tests: behind, current, no demo, unreadable. |
| The release skill says who owns each follower and how to hold it. | |

The website and the cloud build their own followers in their own repositories.

## Time and cost

- **Release time:** unchanged. Followers run after publish. The demo bundle already builds beside the platform builds
  and takes under a minute. The faster-build work in progress is not affected.
- **After publish:** the demo and website should be current within about 30 minutes, the AgentMux Web test environment
  within a few hours.
- **Cost:** no new service. A few more build minutes per release for the demo tour.

## Questions for the operator

1. **May the website and its demo update production by themselves, once their checks pass?** Recommended: **yes.** They
   are static files, the last good version comes back on a failed check, and a switch holds them.
2. **May AgentMux Web's production update by itself?** Recommended: **no, not yet.** It stays your decision. Look again
   after several releases have followed cleanly in the test environment.
3. **Running cost:** recommended: accept a few build minutes per release. Nothing else is added.

Nothing goes to production by itself before this spec is approved.

## Not in scope

Making the release itself faster, mobile releases, turning WinGet or AUR on, and the documentation's pull request.
