# 7. The agent's input goes through one writer thread

## Context

The agent's stdin is a pipe (its stdout and stderr are the pty). `pty::Lines::write_line` wrote a
line with `write_all` under a mutex, on the caller's thread. The session view drives a `Session`
from one task: on a send it moves the session into a pool job and awaits it, and while it waits it
does not read `session.events()`. With partial-message streaming the 256-slot event channel fills,
the reader thread blocks in `blocking_send` and stops reading the pty, the agent blocks on stdout
and stops reading stdin, and a line larger than the pipe buffer never finishes. The kill command
is queued behind the blocked job, and `deny_broken` on the reader thread waits on the same mutex.

`claude::tests::a_large_send_while_the_agent_streams_returns_before_the_agent_reads` reproduces it
at the harness level: a fake agent streams 4000 lines before it reads stdin, the test does not read
events and sends 1 MiB. Before this change the send blocked until the test killed the group.

## Decision

`pty::start` hands the pipe to a `harness-writer` thread and returns a `Stdin` handle. Every write
to the agent (user messages, control and interrupt requests, permission answers, the reader
thread's denials of unreadable asks) is `Stdin::queue_line`, which puts the line on a channel and
returns. Nothing holds a lock across a write.

- Ordering: one unbounded channel, one writer, each line written whole before the next. Lines from
  the session and from the reader thread interleave only at line boundaries, in the order queued.
- Back-pressure: none in the queue. What it holds is what the engineer typed or pasted (with
  images) and a few small control lines per action; the denials from the reader are one per
  unreadable ask, which the agent itself produces at the rate it is read. The queue lives as long
  as the session: a kill or the agent's exit drops it.
- Errors: `queue_line` fails at once (`BrokenPipe`) once the agent has exited or the writer has
  stopped, so a send after that still gives the draft back as before. A write that fails after the
  line was queued (the agent closed stdin or died with input pending) is reported once, from the
  writer thread, as a `SessionEvent::Error` ("input not delivered to claude: <kind>"); the writer
  then stops and later sends fail at once. A kill by the engineer reports nothing. The draft of a
  message whose late write failed is not given back: the message is already in the transcript.
- Shutdown: the pipe is non-blocking; the writer naps (1 to 20 ms) while the pipe is full and gives
  up when the agent's process group is gone, so a grandchild that keeps the pipe open cannot hold
  the thread. It also ends when every `Stdin` handle is dropped and the queue is empty. Kill and
  drop never wait for it.

`Session::send` and the other input calls keep their `io::Result`; `Ok` now means queued. The UI
loop is unchanged: its pool job returns at once, so it goes back to reading events.

## Consequences

A large send no longer blocks the session task, and `Kill` is handled while a write is pending.
The writer thread is one more thread per session. Writes are no longer acknowledged by the time
`send` returns; the transcript records a message when it is queued, as it recorded it when the
pipe buffer took it.
