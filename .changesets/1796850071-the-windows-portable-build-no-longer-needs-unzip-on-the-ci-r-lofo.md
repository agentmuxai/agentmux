---
type: patch
---

The Windows portable build no longer needs unzip on the CI runner: it falls back to 7z, then to .NET's zip reader (the hosted Windows image dropped unzip, which failed the 0.60.67 release's Windows build)
