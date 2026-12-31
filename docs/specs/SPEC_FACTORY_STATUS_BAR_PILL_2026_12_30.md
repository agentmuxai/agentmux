# Spec: a Factory pill in the status bar

**Status:** living, 2026-12-30. Built as approved from the pictures.

## What a person gets

At a glance, how the factories are doing; one click to the part that needs them.

## The pill

One item on the right of the status bar, with an icon and **one** statement, the most pressing that is true:

| When | It says | Icon | Colour |
|---|---|---|---|
| A task waits for you | "2 waiting for you" | a question mark | warning |
| Else a task stopped with a failure in the last 24 hours | "1 stopped" | a warning triangle | error |
| Else tasks are being worked | "3 working" | the factory | none |
| Else | "Factory" | the factory | none |

With no factory there is no item. No sound and no pulsing. It hides with the status bar; no built-in item has a switch of its own.
A cancelled task is not a failure. A narrow bar keeps the icon and
the number, at the same step as the dreams item; the icon's shape still says which state it is, and the full words stay in the tooltip and the accessible name. With nothing going on it is the icon alone.

Working has no colour on purpose: in some themes the accent sits close to the warning or error colour.

## The panel

A click opens a panel above the item. Per factory: its name, then a line for each task that waits, stopped or is being
worked, with the task's title and the same words as the pill. A factory with none says "Nothing going on". A line opens that
task on its board; **Open Factories** opens the pane. Long lists show the first five of a factory and then "and N more",
which opens the Work tab filtered to it.

## Rules

- It reads what the Factory's Work tab reads and sorts a task the same way, so the two never disagree. It keeps no counts of
  its own.
- Every state is in words as well as colour. It is reached and used by keyboard and read by a screen reader like the other
  items.
- It reads the tasks when the work queue changes, at most once in a few seconds, and every 30 seconds, because an agent that
  starts to wait or is answered changes no queue. Which boards are factories it reads at the start, on return to the window
  and every 30 seconds, not on queue changes: the board list is large. A new factory shows within 30 seconds.
- It reads nothing while nobody can see the window. A read that failed is tried again, and a state from before it says so.

## Not in this version

Gates waiting on an agent, how long a task has waited, and acting on a task from the panel (approve, answer): the task's own
place does that.
