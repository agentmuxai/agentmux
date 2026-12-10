---
type: patch
---

ci: Linux jobs run on ubuntu-24.04, because ubuntu-latest moved to 26.04, whose runner has no Ubuntu archive in apt, so the release's Linux test job could not install its packages
