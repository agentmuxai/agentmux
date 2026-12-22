---
type: patch
---

LAN on Windows: after an upgrade AgentMux no longer opens sockets that make Windows ask and block the new version

The Windows Firewall setup now opens the ports AgentMux Headless serves on (7380 and 7381 by default), not only the desktop range, so a Headless computer can be reached after the step; a computer set up before is asked once more.
