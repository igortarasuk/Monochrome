# Skill draft fixtures (SK1)

Captured with git 2.56.0 from a scratch repository: a branch of three
commits merged into `main` with `--no-ff` after a commit on `main`.
The drafter reads the merge's first parent up to the branch tip.

```sh
export HOME="$PWD/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null LC_ALL=C
export GIT_AUTHOR_NAME="Ada Lovelace" GIT_AUTHOR_EMAIL=ada@example.com
export GIT_COMMITTER_NAME="Ada Lovelace" GIT_COMMITTER_EMAIL=ada@example.com
at() { export GIT_AUTHOR_DATE="2026-11-01T$1:00:00+02:00" GIT_COMMITTER_DATE="2026-11-01T$1:00:00+02:00"; }
git init -q -b main widget && cd widget
at 10; printf 'stages: [build]\n' > ci.yml && git add ci.yml && git commit -qm base
git switch -qc ENG-1-deploy
at 11; mkdir -p deploy && printf 'run\n' > deploy/run.sh && git add deploy && git commit -qm "Add the deploy script"
at 12; printf 'stages: [build, deploy]\n' > ci.yml && printf 'old\n' > 'my notes.md' && git add -A && git commit -qm "Wire deploy into CI"
at 13; git rm -q 'my notes.md' && git commit -qm "Drop the notes"
git switch -q main
at 14; printf 'readme\n' > README.md && git add README.md && git commit -qm "Add a readme"
at 15; git merge -q --no-ff -m "Merge branch 'ENG-1-deploy'" ENG-1-deploy
git rev-list --first-parent --merges --parents --max-count=500 main > ../rev-list-merges-parents.txt
P1=$(git rev-parse HEAD^1); TIP=$(git rev-parse ENG-1-deploy)
git -c core.quotePath=false log --no-merges --reverse --format=%x1e%s --name-only "$P1..$TIP" > ../log-subjects-name-only.txt
```
