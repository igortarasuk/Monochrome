# GitHub captures for the project mode

Captured 2026-11-08 by the owner with `gh` (the owner's account, read-only calls),
reduced and anonymised: login -> `acme-dev`/`acme-org`, ids -> 1/2, repository
names replaced, every URL key dropped; the keys the parser reads
(`permissions`, `default_branch`, `fork`, ...) are the API's own values.

- `repo_admin.json`: `gh api repos/:o/:r` of the owner's own fork: admin, push true,
  default branch `monochrome`.
- `repo_noadmin.json`: the same of a public repo without rights: push false.
- `user.json`: `gh api user` (login, type).
- `protection_unprotected.{json,err}`: `gh api repos/:o/:r/branches/<default>/protection`
  on the unprotected default branch: HTTP 404, `gh: Branch not protected (HTTP 404)`.
- `protection_not_visible.{json,err}`: the same where the user is not admin:
  HTTP 404 `gh: Not Found (HTTP 404)` (indistinguishable from "cannot read").
- `protection_branch_not_found.{json,err}`: a branch that does not exist: HTTP 404
  `gh: Branch not found (HTTP 404)`.

NOT captured: a protected branch (HTTP 200 with the rules). Until it is, a
protected default reads as unreadable (direct until a push is refused).
