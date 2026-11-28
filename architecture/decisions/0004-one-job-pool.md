# 4. One job pool for work off the UI thread

## Context

The UI crate ran background work three ways. `Pool::run` put a closure on tokio's blocking pool and
turned a panic into `None`. `off_ui` started a thread per call and did the same for layout reads and
writes, notification delivery, the permission prompt and the planner start. A few views spawned
their own threads. Both runners carried a `#[cfg(test)]` block that bumped a thread-local counter
the test harness used to wait for idle, so the shipped runner and the tested one were different
code. Nothing could supersede a job: a diff, log or tree read for an old snapshot ran to the end and
the model threw its result away by generation.

`off_ui` was not there to protect the two-worker runtime. `spawn_blocking` does not run on those
workers; it uses tokio's blocking pool, which allows 512 threads by default. A job that waits for
seconds (`deliver` waits up to 5 s for a banner, `ask_permission` up to 120 s) occupies one blocking
thread and starves nothing.

## Decision

`mono_ui::pool::Pool` is the only way the UI runs a blocking job: `run` (a future, `None` on panic),
`task` (an iced task) and `sleep`. `off_ui` is deleted and its callers use `Pool::task`.

The count of jobs in flight is a field of `Pool`, empty in production. The test harness builds its
pool with `testing::counting_pool`, so tests run the same `run` as the shipped app.

A request that a newer one replaces gets a `Lane` and a key that only grows (the repository
generation, which the views already use). `Pool::task_in(lane, key, ..)` records the key; a job whose
lane has seen a larger key by the time the job starts does not run and sends no message. A running
or finished job is not interrupted or dropped there: several handlers accept a late result on
purpose (`offer_newer`), and the model's generation checks stay the authority on what a result is
worth. Applied to the snapshot jobs: tree, log, committed layer, numstat, diff. Branches are not on a
lane because their handler also does reload bookkeeping that every issued job must reach.

The runtime caps the blocking pool at 32 threads. Without a cap every job starts at once and a
"not started yet" job almost never exists; with it, a burst of snapshots queues and the superseded
reads are skipped. The cap is far above what the UI runs together.

## Consequences

A new off-thread job is `pool.task(..)`; a snapshot-driven one is `pool.task_in(..)` with a lane
beside the others in `RepoView`. A job can still block a blocking thread; 32 of them stuck at once
would delay the rest, so a job that waits for minutes needs its own timeout, as the permission prompt
has.

Not done: a cancellation flag passed into running jobs so a search or a log walk stops early.
Search and lint already have their own flags; a general one would touch every job signature for jobs
that finish in milliseconds. The lane key is the place to add it: `task_in` could hand the job a
`&Lane` and the key, and the job would test `superseded` between steps.

Left as threads, on purpose: the terminal reader and reaper (one per terminal, they live as long as
the pty), the notification and badge listeners (process lifetime), the sound cue (detached, waits for
a player child). `publish_team` moves with the services task.
