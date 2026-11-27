# Sync fixtures (W2)

Captured with git 2.55.0 from a scratch repository with one session
worktree. No absolute path appears in the output; the worktree sat at
`/srv/acme/widget/.monochrome-worktrees/0a0b0c0d` in the same layout.

```sh
export HOME="$PWD/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null LC_ALL=C
export GIT_AUTHOR_NAME="Ada Lovelace" GIT_AUTHOR_EMAIL=ada@example.com
export GIT_COMMITTER_NAME="Ada Lovelace" GIT_COMMITTER_EMAIL=ada@example.com
at() { export GIT_AUTHOR_DATE="2026-10-21T$1:00:00+03:00" GIT_COMMITTER_DATE="2026-10-21T$1:00:00+03:00"; }
git init -q -b main widget && cd widget
at 10; printf 'one\ntwo\nthree\n' > a.txt && git add a.txt && git commit -qm base
git worktree add -q -b task .monochrome-worktrees/0a0b0c0d
cd .monochrome-worktrees/0a0b0c0d
at 11; printf 'one\nTWO\nthree\n' > a.txt && git commit -qam "Shout the second line"
at 12; printf 'new file\n' > b.txt && git add b.txt && git commit -qm "Add a second file"
cd ../..
at 13; git cherry-pick "$(git rev-parse task~1)"
B=$(git merge-base main task)
git merge-base main task > merge-base.txt
git rev-list --reverse --topo-order --no-commit-header \
  '--format=%H%x00%P%x00%an%x00%aI%x00%s%x00%D%x00' "$B..task" > rev-list.txt
git cherry main task > cherry.txt
git -c core.quotePath=false --no-optional-locks diff --no-color --no-ext-diff \
  --src-prefix=a/ --dst-prefix=b/ -M -U3 "$B" task -- > diff-base-tip.txt
```

`cherry.txt` has one commit already applied on `main` (`-`, picked
with a new id) and one not (`+`). `rev-list.txt` lists both, oldest
first; `diff-base-tip.txt` is one modified and one added file.

Fix round (same repository, continued):

```sh
git log --no-walk=unsorted -p --no-color --no-ext-diff --format='commit %H' \
  55e32b25dd029c853dd9669fe7aeb3082a1da95e 26069c9b7d2bff600cc33810c9129bcb97f37acc -- \
  | git patch-id --stable > patch-id-picked.txt
git log -p --no-color --no-ext-diff --format='commit %H' \
  4453527ad1242963aa0170dfe208f2522b255a54..main -- \
  | git patch-id --stable > patch-id-landed.txt
printf 'mine\n' > b.txt
git cherry-pick 26069c9b7d2bff600cc33810c9129bcb97f37acc 2> cherry-pick-untracked-stderr.txt
```

The landed pick `2cd4c55` shares its patch id with `55e32b2`. The last
pick is refused before it starts (exit 128): no `CHERRY_PICK_HEAD`, no
sequencer; the stderr names the untracked file in the way.
