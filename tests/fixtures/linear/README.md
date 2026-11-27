`cycle_labels.json` is derived from `cycle_current.json` (its label ids and names), not captured.
`update_labels_add.json`, `update_labels_restore.json`, `update_due_date.json`, `update_due_date_restore.json`: captured 2026-10-20 from `issueUpdate` (labelIds, dueDate) on a test issue, then restored; identifier and label names redacted, ids kept.
`claude_classify.json`: captured 2026-11-26 from `claude -p --restricted --no-session-persistence --model haiku --output-format json --json-schema` on a neutral ticket; session id zeroed.
`hygiene_closed.json`: captured 2026-11-26 from `issues` (completed, one week, whole team) with `labels(first: 1)` and `comments(first: 1)`; 18 of 100 nodes kept, identifiers, titles, people and ids replaced, timestamps and field shapes kept.
