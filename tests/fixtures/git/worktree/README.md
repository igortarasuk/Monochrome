# git worktree fixtures

Captured with git 2.55.0 from a scratch repository, then every
absolute path rewritten to `/srv/acme/widget`.

```sh
export HOME="$PWD/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null LC_ALL=C
git init -q -b main widget && cd widget
echo a > a && git add a && git commit -qm base
git branch feat; git branch locked-br; git branch gone-br; git branch space-br
W=.monochrome-worktrees
git worktree add -q "$W/1a2b3c4d" feat
git worktree add -q --detach "$W/5e6f7a8b" HEAD
git worktree add -q "$W/9c0d1e2f" locked-br
git worktree lock --reason "on a removable disk" "$W/9c0d1e2f"
git worktree add -q "$W/a1b2c3d4" gone-br && rm -rf "$W/a1b2c3d4"
git worktree add -q "$W/with space" space-br
git worktree list --porcelain -z > list-porcelain-z.txt
```

`list-porcelain-z.txt` holds the main checkout, one worktree on a
branch, one detached, one locked with a reason, one prunable (its
directory deleted) and one with a space in its path.
