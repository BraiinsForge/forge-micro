---
paths:
  - "**/*.rs"
---

# Metric exports

**Each crate exports its own metrics, at the place that obtains the
value.** The contract of the store is the rustdoc of `ubos_metrics`,
and the contract of a series is the rustdoc of the crate that pushes it,
which the catalogue in `docs/METRICS.md` names; this file holds the
rules a change must not break.

- **A task that only exports is banned.** No task, and no macro that
  declares one, reads a value that other code owns and pushes it. A
  board spawns no task for a metric.
- **`ubos-metrics` exports no metric of another crate.** It is the
  store and the render. Its ingest task pushes its own
  `metrics_dropped` and nothing else.
- **Push the value where it is obtained or measured.** The code that
  writes a state or takes a reading pushes it in the same place. A
  value that changes seldom is a constant, pushed at each change.
- **A ticker is the exception, and it stays in the task of the owner.**
  A value that changes too often for a push at each change, a share
  counter for one, goes out on an interval from the task that already
  owns it. That task gains an arm or a deadline; no task is added.
