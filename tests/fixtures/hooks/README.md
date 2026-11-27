Claude Code hook input used by the audit view tests.

`post_bash.json`: captured from a live Claude Code 2.1.309 session
(PostToolUse for a Bash call), values replaced by placeholders.
Re-capture it from a real session (a hook that copies stdin to a file)
when the CLI's hook input format changes.
