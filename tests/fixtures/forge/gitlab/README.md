# GitLab captures for the project mode

Captured 2026-11-08 by the owner with `glab 1.128.0 (519ea19f7)` on a self-hosted
GitLab (read-only calls), reduced and anonymised: ids -> 1/10+, no hostnames,
project paths or users; the keys the parser reads are the API's own values.

Three projects, one set of files each (`direct_`, `mr_`, `nopush_`):

- `*_project.json`: `glab api projects/<path>`: `default_branch` and `permissions`
  (`project_access` null, `group_access.access_level` 40 / 30 / 50).
- `*_protected_main.json`: `glab api projects/<path>/protected_branches/main`,
  HTTP 200: `push_access_levels` (40 maintainers; 40; 0 = no one) and the merge levels.
- `*_protected_404.{json,err}`: the same on a branch that is not protected: HTTP 404
  `{"message":"404 Not found"}`, stderr `glab: 404 Not found (HTTP 404)`.

Expected modes: `direct` (push 40, access 40) Direct; `mr` (push 40, access 30) MR;
`nopush` (push 0 = no one, access 50) MR for everyone.

NOT captured: a push level scoped to a user or a group (`user_id`/`group_id`
non-null); it reads as unreadable. `projects/:id/members/all/<uid>` is not used:
`permissions` of the project already carries the effective access.
