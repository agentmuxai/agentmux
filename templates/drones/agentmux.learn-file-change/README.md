# Learn: start a drone when a file changes

- **The trigger** watches the folder in `folder` and starts a run when a file whose name matches `glob` appears or changes. `{{trigger.root}}` is the watched folder.
- **Say a file changed** is a Message step.

What started a run is text from outside the drone. `{{trigger.…}}` fields are marked as outside text on the step that uses them; keep them out of steps that change something outside AgentMux.

Next: "New file summary" has an agent read the changed files and summarise them.
