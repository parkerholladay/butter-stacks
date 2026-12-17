#!/usr/bin/env bash
set -euo pipefail

fail() {
  printf 'prepare-release: %s\n' "$*" >&2
  exit 1
}

for variable in GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_REPLACE_REF_BASE \
  GIT_NAMESPACE GIT_CONFIG GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM GIT_CONFIG_COUNT \
  GIT_CONFIG_PARAMETERS; do
  if [[ ${!variable+x} ]]; then
    fail "refusing Git environment override: $variable is set; unset it and retry"
  fi
done

script_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P) ||
  fail "cannot resolve checkout root"
command -v git >/dev/null 2>&1 || fail "Git is required"
command -v cargo >/dev/null 2>&1 || fail "Cargo is required"
command -v release-plz >/dev/null 2>&1 || fail "release-plz 0.4.3 is required"

cd -- "$script_root"
inside=$(git rev-parse --is-inside-work-tree 2>/dev/null) ||
  fail "run this script from a non-bare Git checkout"
[[ $inside == true ]] || fail "bare repositories are not supported"
top=$(git rev-parse --show-toplevel 2>/dev/null) || fail "cannot resolve Git checkout root"
top=$(cd -- "$top" && pwd -P)
[[ $top == "$script_root" ]] || fail "script root does not match the Git checkout"

branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null) ||
  fail "detached HEAD is not supported; check out main and retry"
[[ $branch == main ]] || fail "expected checked-out main, found '$branch'"
head=$(git rev-parse --verify HEAD) || fail "cannot resolve HEAD"
origin_main=$(git rev-parse --verify refs/remotes/origin/main 2>/dev/null) ||
  fail "origin/main is missing; fetch and update main before retrying"
[[ $head == "$origin_main" ]] || fail "main is not at the local origin/main snapshot; fetch and update main"

status=$(GIT_OPTIONAL_LOCKS=0 git status --porcelain=v1 --untracked-files=all) ||
  fail "cannot inspect Git status"
[[ -z $status ]] || fail "working tree is not clean; commit or move local changes before retrying"

if git check-ignore -q -- CHANGELOG.md; then
  fail "CHANGELOG.md is ignored; remove the ignore rule before preparing a release"
else
  result=$?
  [[ $result == 1 ]] || fail "could not check whether CHANGELOG.md is ignored (git exit $result)"
fi
[[ -f release-plz.toml ]] || fail "release-plz.toml is required"
release_version=$(release-plz --version 2>/dev/null) || fail "cannot run release-plz"
[[ $release_version == "release-plz 0.4.3" ]] || fail "expected release-plz 0.4.3, found '$release_version'"
export RUSTUP_AUTO_INSTALL=0 CARGO_NET_OFFLINE=true
cargo pkgid --locked --offline butter-stacks >/dev/null 2>&1 ||
  fail "cannot resolve the locked butter-stacks package version with Cargo offline"

scratch_branch="butter-release-prep-$$"
if git show-ref --verify --quiet "refs/heads/$scratch_branch"; then
  fail "scratch branch already exists: $scratch_branch"
fi
git switch --no-track -c "$scratch_branch" ||
  fail "could not create scratch branch '$scratch_branch'"
recovery="Generated release files are preserved on branch '$scratch_branch' in $script_root."

if ! env -u GITHUB_TOKEN -u GH_TOKEN -u GIT_TOKEN -u GH_ENTERPRISE_TOKEN -u GITHUB_ENTERPRISE_TOKEN release-plz update --config release-plz.toml \
  --repo-url https://github.com/parkerholladay/butter-stacks; then
  printf 'prepare-release: release-plz failed. %s\n' "$recovery" >&2
  exit 1
fi

package_id=$(cargo pkgid --locked --offline butter-stacks 2>/dev/null) ||
  fail "cannot resolve the updated butter-stacks package version. $recovery"
version=${package_id##*#}
version=${version##*@}
[[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
  fail "release-plz returned an unsupported stable version: '$version'. $recovery"

generated_status=$(GIT_OPTIONAL_LOCKS=0 git status --porcelain=v1 --untracked-files=all) ||
  fail "cannot inspect generated release files. $recovery"
if [[ -z $generated_status ]]; then
  git switch main || { printf 'prepare-release: no release due, but could not return to main. %s\n' "$recovery" >&2; exit 1; }
  git branch -d "$scratch_branch" ||
    fail "no release due, but could not remove scratch branch '$scratch_branch'"
  printf 'No release is due; checkout remains on clean main.\n'
  exit 0
fi

paths=()
has_changelog=false
while IFS= read -r status_line; do
  [[ -n $status_line ]] || fail "malformed Git status output. $recovery"
  code=${status_line:0:2}
  path=${status_line:3}
  case "$path" in
    Cargo.toml|Cargo.lock)
      [[ $code == ' M' ]] || fail "release-plz made unsupported change '$code $path'. $recovery"
      paths+=("$path") ;;
    CHANGELOG.md)
      [[ $code == ' M' || $code == '??' ]] ||
        fail "release-plz made unsupported change '$code $path'. $recovery"
      has_changelog=true
      paths+=("$path") ;;
    *) fail "release-plz changed unexpected path '$path'. $recovery" ;;
  esac
done <<< "$generated_status"
[[ $has_changelog == true ]] || fail "release-plz did not generate or modify CHANGELOG.md. $recovery"

release_branch="release-plz-v$version"
if git show-ref --verify --quiet "refs/heads/$release_branch"; then
  fail "release branch already exists: $release_branch. $recovery"
fi
git branch -m "$release_branch" ||
  fail "could not rename scratch branch to '$release_branch'. $recovery"

subject="chore(release): v$version"
git add -- "${paths[@]}" ||
  fail "could not stage release files. Review the preserved branch and index."
if ! git commit --only -m "$subject" -- "${paths[@]}"; then
  printf 'prepare-release: commit failed; release files and index are preserved on %s.\n' "$release_branch" >&2
  exit 1
fi

actual_branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null) ||
  fail "cannot verify current branch. Commit is preserved on '$release_branch'; no PR title is ready."
commit_line=$(git rev-list --parents -n 1 HEAD 2>/dev/null) ||
  fail "cannot verify commit ancestry. Commit is preserved on '$release_branch'; no PR title is ready."
read -r -a commit_ancestry <<< "$commit_line"
actual_subject=$(git log -1 --format=%s 2>/dev/null) ||
  fail "cannot verify commit subject. Commit is preserved on '$release_branch'; no PR title is ready."
actual_paths=$(git diff-tree --no-commit-id --name-only -r HEAD 2>/dev/null | LC_ALL=C sort) ||
  fail "cannot verify committed paths. Commit is preserved on '$release_branch'; no PR title is ready."
expected_paths=$(printf '%s\n' "${paths[@]}" | LC_ALL=C sort)
clean_status=$(GIT_OPTIONAL_LOCKS=0 git status --porcelain=v1 --untracked-files=all) ||
  fail "cannot verify final checkout. Commit is preserved on $release_branch."
[[ $actual_branch == "$release_branch" && ${#commit_ancestry[@]} == 2 &&
  ${commit_ancestry[1]} == "$head" &&
  $actual_subject == "$subject" && $actual_paths == "$expected_paths" &&
  -z $clean_status ]] ||
  fail "commit postconditions failed; inspect the preserved commit on '$release_branch'. No PR title is ready."

common_dir=$(git rev-parse --path-format=absolute --git-common-dir) ||
  fail "cannot locate tracking state. Commit is preserved on '$release_branch'."
printf 'Release branch: %s\n' "$release_branch"
printf 'PR title: %s\n' "$subject"
if [[ ! -e "$common_dir/butter-stacks" ]]; then
  printf 'bs init main\n'
fi
printf '%s\n' 'bs track --parent main' 'bs submit --dry-run' 'bs submit'
