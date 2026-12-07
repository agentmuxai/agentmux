---
type: patch
---

The cargo config no longer sets RUST_MIN_STACK for every process: it reached rustc, which overflowed its stack compiling minidump-common on Windows
