# Refused pushes

Captured 2026-11-08 by the owner (stderr of `git push`, exit non-zero, stdout
empty), host, project and user anonymised:

- `push-refused-gitlab.txt`: a developer pushing HEAD to the protected `main` of a
  self-hosted GitLab: `remote: GitLab: You are not allowed to push code to protected
  branches`, ` ! [remote rejected] HEAD -> main (pre-receive hook declined)`; the
  known_hosts warning line is noise.
- `push-refused-github-403.txt`: a user with no permission at all pushing to a public
  GitHub repository: `remote: Permission to ... denied to ...` and HTTP 403.

NOT captured: a GitHub protected-branch refusal (`GH006`, "Protected branch update
failed"); it is handled only by the generic `[remote rejected] ... protected branch`
form if it appears.

STILL WANTED (hand-written variants stand in for them in the tests): a real GitLab
push declined by a push rule (commit-message pattern, file size or secret
detection): `pre-receive hook declined` WITHOUT the "protected branches" line,
which must not flip the project; and a GitHub push rejected by a protected
branch (`GH006`).
