---
type: patch
---
Messages handed to the cloud relay now keep the window they were promised and their outcome across a restart: the send answer states the relay's actual window, a message still unconfirmed when its window ends is reported to its sender once and reads `gave up` when asked for by either of its ids, and sending the same message again no longer delivers it twice.
