# Learn: file a task from a drone

- **File the task** is a Task step. It creates a Kanban task with the title in `title`, for the agent in `target` (empty means the backlog).
- Its **dedupe key** (`agentmux.learn-file-a-task:{{param.title}}`) makes a repeat run add a note to the task it already filed instead of filing a second one. Change the key to change what counts as the same problem.

Next: "Check and file a task" runs an agent's check on a schedule and files a task only when the check finds a problem.
