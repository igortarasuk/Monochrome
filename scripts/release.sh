#!/usr/bin/env bash
# Bumps the workspace version, dates the changelog and tags the release.
# usage: scripts/release.sh <version>      e.g. 0.2.0 or 0.2.0-rc.1
set -euo pipefail

version="${1:?usage: scripts/release.sh <version>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || {
  echo "not a semver version: $version" >&2
  exit 1
}
[[ "$(git branch --show-current)" == "main" ]] || {
  echo "release from main" >&2
  exit 1
}
[[ -z "$(git status --porcelain)" ]] || {
  echo "working tree is not clean" >&2
  exit 1
}
git rev-parse -q --verify "refs/tags/v$version" >/dev/null && {
  echo "tag v$version already exists" >&2
  exit 1
}

python3 - "$version" <<'PY'
import datetime, pathlib, re, sys

version = sys.argv[1]
cargo = pathlib.Path("Cargo.toml")
text = cargo.read_text()
text = re.sub(r'(\[workspace\.package\]\nversion = )"[^"]+"', rf'\1"{version}"', text, count=1)
text = re.sub(r'(mono-[a-z]+ = \{ path = "[^"]+", version = )"[^"]+"', rf'\1"{version}"', text)
cargo.write_text(text)

log = pathlib.Path("CHANGELOG.md")
text = log.read_text()
head = "## [Unreleased]\n"
start = text.index(head) + len(head)
end = text.index("\n## [", start)
if not text[start:end].strip():
    sys.exit("CHANGELOG.md: the Unreleased section is empty")
today = datetime.date.today().isoformat()
text = text[:start] + f"\n## [{version}] - {today}\n" + text[start:]
repo = "https://github.com/igortarasuk/Monochrome"
text = re.sub(r"^\[Unreleased\]: .*$", f"[Unreleased]: {repo}/compare/v{version}...HEAD", text, count=1, flags=re.M)
prev = re.search(r"^## \[(\d[^\]]*)\]", text[text.index(f"## [{version}]") + 4:], re.M)
link = f"[{version}]: {repo}/compare/v{prev.group(1)}...v{version}" if prev else f"[{version}]: {repo}/releases/tag/v{version}"
text = text.replace(f"[Unreleased]: {repo}/compare/v{version}...HEAD\n", f"[Unreleased]: {repo}/compare/v{version}...HEAD\n{link}\n", 1)
log.write_text(text)
PY

cargo update --workspace --quiet
git add Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "release: v$version"
git tag -a "v$version" -m "v$version"
echo "Tagged v$version. Push with: git push origin main v$version"
