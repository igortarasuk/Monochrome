Lint fixtures: output captured from the real tools.

- `ansible_lint_worktree.json`: `ansible-lint --offline -f json`, run on
  2026-10-30 with ansible-lint 26.9.0 (ansible-core 2.21.5), at the root
  of a fake repository `acme`. The repository holds one task file and one
  linked session worktree under `.monochrome-worktrees/0a0b0c0d`. It was
  captured without `--exclude`, so it shows the leak: four findings in
  the main tree, four in the worktree copy.

The other files are outputs of ansible-lint, golangci-lint and tflint. The
tests depend on their paths and line numbers; role and task names in the
ansible-lint findings were replaced with generic ones.
