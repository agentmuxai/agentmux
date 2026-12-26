---
type: patch
---

Move in: waiting memory passes whose work you marked private or skipped are all held before the next pass starts, instead of each reading queued until its turn; a held pass's reason stays true after you unmark the work, and the summary marks skipped domains as well as private ones
