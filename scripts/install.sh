#!/bin/sh

fail() {
  printf 'Butter Stacks: %s\n' "$*" >&2
  exit 1
}

confirm() {
  [ "$interactive" = yes ] && [ -t 2 ] && ( : </dev/tty ) 2>/dev/null || return 1
  printf '%s [y/N] ' "$1" >&2
  IFS= read -r answer </dev/tty || return 1
  case "$answer" in
    y|Y|[Yy][Ee][Ss]) return 0 ;;
    *) return 1 ;;
  esac
}

select_target() {
  host="$(uname -s)/$(uname -m)"
  case "$host" in
    Linux/x86_64) target=x86_64-unknown-linux-musl ;;
    Linux/aarch64|Linux/arm64) target=aarch64-unknown-linux-musl ;;
    Darwin/arm64) target=aarch64-apple-darwin ;;
    Darwin/x86_64)
      [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ] ||
        fail "unsupported host: $host (macOS requires Apple Silicon)"
      target=aarch64-apple-darwin ;;
    *) fail "unsupported host: $host (requires Linux x86_64, Linux ARM64 or Apple Silicon macOS)" ;;
  esac
}

download() {
  curl -q -fsSL --proto '=https' --proto-redir '=https' -o "$stage/$2" "$releases/$1" ||
    fail "could not download $1"
}

get_digest() {
  if command -v sha256sum >/dev/null 2>&1; then
    result=$(sha256sum <"$1") || return 1
  else
    result=$(shasum -a 256 <"$1") || return 1
  fi
  printf '%s\n' "${result%% *}"
}

stage_release() {
  location=latest/download
  if [ -n "$version" ]; then
    location=download/v$version
  fi
  download "$location/SHA256SUMS" sums
  row=$(awk -v target="$target" '
    $2 ~ /^butter-v[0-9]+\.[0-9]+\.[0-9]+-/ {
      suffix = $2
      sub(/^butter-v[0-9]+\.[0-9]+\.[0-9]+-/, "", suffix)
      if (suffix != target ".tar.gz") next
      if (length($1) != 64 || $1 !~ /^[a-f0-9]+$/ || $0 != $1 "  " $2) exit 1
      count++
      print $1, $2
    }
    END { if (count != 1) exit 1 }
  ' "$stage/sums") || fail "expected exactly one SHA256SUMS entry for $target"
  expected=${row%% *}
  archive=${row#* }
  stem=${archive%.tar.gz}
  resolved=${stem#butter-v}
  resolved=${resolved%%-*}
  [ -z "$version" ] || [ "$version" = "$resolved" ] || fail "release version mismatch"
  version=$resolved

  download "download/v$version/$archive" archive
  actual=$(get_digest "$stage/archive") || fail "cannot compute SHA256 (need sha256sum or shasum)"
  [ "$actual" = "$expected" ] || fail "SHA256 mismatch for $archive"

  # Stream only the regular member; never let tar create paths or links.
  member=$stem/bs
  tar -tzvf - "$member" <"$stage/archive" >"$stage/list" ||
    fail "cannot read $archive"
  awk -v member="$member" 'NR != 1 || !/^-/ || $NF != member { exit 1 }
    END { if (NR != 1) exit 1 }' "$stage/list" || fail "expected one regular $member"
  tar -xzOf - "$member" <"$stage/archive" >"$stage/bs" || fail "cannot extract $member"
  chmod 755 "$stage/bs"
  reported=$("$stage/bs" --version) || fail "cannot run downloaded bs"
  [ "$reported" = "bs $version" ] || fail "downloaded bs does not report bs $version"
  digest=$(get_digest "$stage/bs") || fail "cannot compute bs SHA256"
  printf 'bs %s %s\n' "$version" "$digest" >"$stage/receipt"
}

check_destination() {
  for path in "$binary" "$receipt"; do
    if [ -L "$path" ] || { [ -e "$path" ] && [ ! -f "$path" ]; }; then
      fail "refusing to replace $path; use --install-dir DIR"
    fi
  done
  if [ -f "$receipt" ]; then
    saved=$(awk '
      NR != 1 || $1 != "bs" || $2 !~ /^[0-9]+\.[0-9]+\.[0-9]+$/ ||
        length($3) != 64 || $3 !~ /^[a-f0-9]+$/ { exit 1 }
      { print $1, $2, $3 }
      END { if (NR != 1) exit 1 }
    ' "$receipt") && printf '%s\n' "$saved" | cmp -s - "$receipt" ||
      fail "unrecognized $receipt; use --install-dir DIR"
    if [ -f "$binary" ] && current=$(get_digest "$binary") && [ "$current" = "${saved##* }" ]; then
      return
    fi
  fi
  if [ -f "$binary" ]; then
    confirm "Replace unmanaged or modified file $binary?" ||
      fail "kept $binary; use --install-dir DIR to install elsewhere"
  fi
}

commit_release() {
  if [ -f "$receipt" ]; then
    cp -p "$receipt" "$stage/previous"
  fi
  trap '' HUP INT TERM
  mv -f "$stage/receipt" "$receipt" || fail "cannot update $receipt"
  if ! mv -f "$stage/bs" "$binary"; then
    if [ -f "$stage/previous" ]; then
      mv -f "$stage/previous" "$receipt" || fail "cannot restore $receipt"
    else
      rm -f "$receipt" || fail "cannot remove $receipt"
    fi
    fail "cannot replace $binary; previous binary unchanged"
  fi
  trap 'exit 1' HUP INT TERM
}

update_profile() {
  case "$profile" in
    /*) ;;
    *) return 1 ;;
  esac
  [ ! -L "$profile" ] && { [ ! -e "$profile" ] || [ -f "$profile" ]; } || return 1
  if [ "${SHELL##*/}" = fish ]; then
    quoted=$(printf '%s\n' "$dir" | sed "s/\\\\/\\\\\\\\/g; s/'/\\\\'/g") || return 1
    line="contains -- '$quoted' \$PATH; or set -gx PATH '$quoted' \$PATH"
  else
    quoted=$(printf '%s\n' "$dir" | sed "s/'/'\\\\''/g") || return 1
    line="case \":\$PATH:\" in *':$quoted:'*) ;; *) export PATH='$quoted':\"\$PATH\" ;; esac"
  fi
  if [ -f "$profile" ]; then
    grep -Fqx "$line" "$profile" && return 0
    [ "$?" -eq 1 ] || return 1
  fi
  confirm "Add $dir to PATH in $profile?" || return 1
  mkdir -p "${profile%/*}" && printf '\n%s\n' "$line" >>"$profile"
}

offer_path() {
  remaining=${PATH-}:
  while [ -n "$remaining" ]; do
    entry=${remaining%%:*}
    remaining=${remaining#*:}
    candidate=${entry:-.}/bs
    if [ -f "$candidate" ] && [ -x "$candidate" ] && [ ! "$candidate" -ef "$binary" ]; then
      printf 'Warning: another bs is on PATH at %s. Use %s for Butter Stacks.\n' "$candidate" "$binary" >&2
      break
    fi
  done
  case ":${PATH-}:" in
    *":$dir:"*) return ;;
  esac

  profile=
  case "${SHELL##*/}" in
    bash) profile=$HOME/.bashrc ;;
    zsh) profile=${ZDOTDIR:-$HOME}/.zshrc ;;
    fish) profile=${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish ;;
  esac
  if [ "$interactive" = yes ] && [ -t 2 ] && [ -n "$HOME" ] && update_profile; then
    printf 'Restart your shell to use the updated PATH.\n'
  else
    printf 'Add %s to PATH in your shell configuration, then restart your shell.\n' "$dir"
  fi
}

has_supported_git() {
  # Apple's Git shim can launch the developer tools installer.
  if [ "${host%/*}" = Darwin ] && [ "$(command -v git || :)" = /usr/bin/git ]; then
    xcode-select -p >/dev/null 2>&1 || return 1
  fi
  git --version 2>/dev/null | awk -F '[ .]' '
    /^git version [0-9]+\.[0-9]+/ { ok = $3+0 > 2 || ($3+0 == 2 && $4+0 >= 39) }
    END { exit !ok }'
}

main() {
  set -eu
  export LC_ALL=C
  umask 077
  releases=https://github.com/parkerholladay/butter-stacks/releases
  interactive=yes
  version=
  HOME=${HOME-}
  SHELL=${SHELL-}
  dir=${HOME:+$HOME/.local/bin}
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --version)
        shift
        version=${1-}
        version=${version#v}
        case "$version" in *[!0-9.]*) fail "expected --version X.Y.Z" ;; esac
        printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' ||
          fail "expected --version X.Y.Z" ;;
      --install-dir)
        shift
        dir=${1-}
        case "$dir" in ''|--*) fail "expected --install-dir DIR" ;; esac ;;
      --non-interactive) interactive=no ;;
      *) fail "usage: sh install.sh [--version X.Y.Z] [--install-dir DIR] [--non-interactive]" ;;
    esac
    shift
  done

  select_target
  case "$dir" in
    ''|/*) ;;
    *) dir=$PWD/$dir ;;
  esac
  case "$dir" in
    ''|*:*|*[[:cntrl:]]*) fail "specify a valid PATH directory with --install-dir DIR" ;;
  esac
  while [ "$dir" != / ] && [ "${dir%/}" != "$dir" ]; do dir=${dir%/}; done
  [ ! -L "$dir" ] || fail "refusing symlink directory $dir; use --install-dir DIR"
  binary=$dir/bs
  receipt=$dir/.bs-install
  check_destination
  mkdir -p "$dir" || fail "cannot create $dir; use --install-dir DIR"
  stage=$(mktemp -d "$dir/.bs-install.XXXXXXXX") || fail "cannot stage in $dir"
  trap 'rm -rf "$stage"' EXIT
  trap 'exit 1' HUP INT TERM
  stage_release
  commit_release
  printf 'Installed Butter Stacks %s at %s\n' "$version" "$binary"
  offer_path
  if ! has_supported_git; then
    printf 'Warning: Butter Stacks requires Git 2.39 or later. Install or update Git.\n' >&2
  fi
  printf 'Next: bs help\n'
}

# A truncated pipe must not run main with missing arguments.
{ main "$@"; }
