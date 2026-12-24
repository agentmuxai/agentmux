---
"agentmux": patch
---

Script tests work with macOS's stock tools: the documentation gates and release dry-run handle bash 3.2, the toolchain test symlinks host tools instead of copying them, recovery queries use sqlite3 list output, and release manifest tests skip with a stated reason when OpenSSL lacks Ed25519.
