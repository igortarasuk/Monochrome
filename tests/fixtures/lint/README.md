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
- `govulncheck_findings.json`: `go run golang.org/x/vuln/cmd/govulncheck@latest
  -json ./...` (govulncheck v1.11.0, database of 2026-12-16), run on
  2026-12-21 in a module `example.com/acme/widget` (`go 1.26.0`) whose
  `cmd/widget/main.go` calls `http.ListenAndServeTLS` and imports
  `golang.org/x/text` v0.3.7. Only the messages of three vulnerabilities
  were kept (GO-2026-6089, GO-2026-6611, GO-2022-1059), each unchanged.
- `govulncheck_clean.json`: the same command in `example.com/acme/gadget`
  (`go 1.25.5`); govulncheck needs Go 1.26, so the go command switched to
  go1.26.12 and the standard library was checked as that version. The osv
  messages were dropped; there were no findings.
