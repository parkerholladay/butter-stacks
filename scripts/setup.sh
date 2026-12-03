#!/usr/bin/env bash
set -euo pipefail

fail() {
  printf 'setup: %s\n' "$*" >&2
  exit 1
}

for variable in GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_CONFIG GIT_CONFIG_GLOBAL \
  GIT_CONFIG_SYSTEM GIT_CONFIG_COUNT GIT_CONFIG_PARAMETERS; do
  if [[ ${!variable+x} ]]; then
    fail "refusing Git environment override: $variable is set; unset it and retry"
  fi
done

script_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P) ||
  fail "cannot resolve checkout root"
command -v git >/dev/null 2>&1 || fail "Git is required"
command -v rustup >/dev/null 2>&1 || fail "rustup is required; install rustup 1.28.2 or newer"
command -v cargo >/dev/null 2>&1 || fail "Cargo is required"
if ! rustup set auto-install --help >/dev/null 2>&1; then
  fail "rustup 1.28.2 or newer is required; upgrade rustup and retry"
fi
export RUSTUP_AUTO_INSTALL=0

cd -- "$script_root"
active_toolchain=$(rustup show active-toolchain 2>/dev/null) ||
  fail "cannot resolve the checkout-selected Rust toolchain; from the checkout root run: rustup toolchain install --no-self-update"
active_toolchain=${active_toolchain%% *}
if [[ -z $active_toolchain ]] || ! rustup run "$active_toolchain" rustc --version >/dev/null 2>&1; then
  fail "the checkout-selected Rust toolchain is not installed; from the checkout root run: rustup toolchain install --no-self-update"
fi
if ! rustup run "$active_toolchain" cargo fmt --version >/dev/null 2>&1; then
  fail "rustfmt is unavailable for the checkout-selected toolchain; from the checkout root run: rustup toolchain install --no-self-update"
fi
if ! rustup run "$active_toolchain" cargo clippy --version >/dev/null 2>&1; then
  fail "Clippy is unavailable for the checkout-selected toolchain; from the checkout root run: rustup toolchain install --no-self-update"
fi

hook="$script_root/.githooks/pre-commit"
[[ -x $hook ]] || fail "versioned hook is missing or not executable: $hook"
inside=$(git -C "$script_root" rev-parse --is-inside-work-tree 2>/dev/null) ||
  fail "run this script from a non-bare Git checkout"
[[ $inside == true ]] || fail "bare repositories are not supported"
top=$(git -C "$script_root" rev-parse --show-toplevel 2>/dev/null) ||
  fail "cannot resolve Git checkout root"
top=$(cd -- "$top" && pwd -P)
[[ $top == "$script_root" ]] || fail "script root does not match the Git checkout"

worktree_list=$(git -C "$script_root" worktree list --porcelain) ||
  fail "cannot inspect Git worktrees"
worktree_count=$(printf '%s\n' "$worktree_list" | grep -c '^worktree ')
[[ $worktree_count == 1 ]] ||
  fail "linked worktrees are present; set up hooks only when this repository has one worktree"

hooks_path=
if git -C "$script_root" config --includes --get core.hooksPath >/dev/null 2>&1; then
  hooks_path=$(git -C "$script_root" config --includes --get core.hooksPath) ||
    fail "cannot read core.hooksPath"
  [[ -n $hooks_path ]] || fail "core.hooksPath is explicitly set to an empty value; remove it before setup"
else
  result=$?
  [[ $result == 1 ]] || fail "failed to read core.hooksPath (git config exit $result)"
fi
if [[ -n $hooks_path && $hooks_path != .githooks ]]; then
  fail "core.hooksPath is already set to '$hooks_path'; remove or change it before setup"
fi

if [[ -z $hooks_path ]]; then
  default_hooks=$(git -C "$script_root" rev-parse --git-path hooks) ||
    fail "cannot resolve default hooks directory"
  if [[ $default_hooks != /* ]]; then
    default_hooks="$script_root/$default_hooks"
  fi
  for candidate in "$default_hooks"/*; do
    [[ -e $candidate || -L $candidate ]] || continue
    name=${candidate##*/}
    [[ $name == *.sample ]] && continue
    if [[ -f $candidate && -x $candidate ]]; then
      fail "active legacy Git hook would be displaced: $candidate"
    fi
  done
fi

if [[ $hooks_path != .githooks ]]; then
  git -C "$script_root" config --local core.hooksPath .githooks ||
    fail "could not configure repository-local core.hooksPath"
fi
printf 'Git hooks enabled for this checkout: %s\n' "$hook"
