#!/bin/bash
set -euo pipefail
umask 077
export LC_ALL=C
unset TAR_OPTIONS

fail() {
  printf 'setup-test-shells: %s\n' "$*" >&2
  exit 1
}

if [[ ${1-} == --help ]]; then
  echo "Usage: ./scripts/setup-test-shells.sh"
  echo "Print a private bin directory for completion tests. On Ubuntu 22.04 amd64,"
  echo "download missing test shells from configured APT sources into the user cache."
  exit 0
fi
(( $# == 0 )) || fail "unexpected arguments; see --help"
[[ $OSTYPE == linux* ]] || fail "this helper requires Linux; install the four test shells on PATH"

base=${XDG_CACHE_HOME:-${HOME:?set HOME or XDG_CACHE_HOME}/.cache}
[[ $base == /* && $base != *:* && $base != *[[:cntrl:]]* ]] ||
  fail "set XDG_CACHE_HOME to an absolute directory without colons or control characters"
cache=$base/butter-stacks/test-shells

# A previous invocation's bin must not count as an installation or supply setup tools.
IFS=: read -ra entries <<< "$PATH"
PATH=
for entry in "${entries[@]}"; do
  if [[ -n $entry && $entry != "$cache/"* ]]; then
    PATH=${PATH:+$PATH:}$entry
  fi
done
[[ -x $(type -P bash) ]] || fail "Bash is required on PATH for the completion tests"

[[ $(realpath -m -- "$base") == "$base" ]] ||
  fail "use a canonical XDG_CACHE_HOME without symlinks"
mkdir -p -- "$base"
[[ -O $base && $(stat -c %a "$base") =~ ^[0-7][0145][0145]$ ]] ||
  fail "use a user-owned cache directory not writable by others: $base"
for dir in "$base/butter-stacks" "$cache"; do
  mkdir -p -- "$dir"
  [[ ! -L $dir && -O $dir && $(stat -c %a "$dir") == 700 ]] ||
    fail "expected a private cache directory (mode 700, not a symlink): $dir"
done

exec 9< "$cache"
flock 9
work=$(mktemp -d "$cache/.setup.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/home"

probe_shell() {
  local version
  local -a probe=(env -i HOME="$work/home" TMPDIR="$work/home" PATH="$PATH"
                  POWERSHELL_TELEMETRY_OPTOUT=1 POWERSHELL_UPDATECHECK=Off "$1")
  case $1 in
    fish) "${probe[@]}" -c 'complete -C "echo "' >/dev/null ;;
    zsh) "${probe[@]}" -c 'zmodload zsh/zpty' >/dev/null ;;
    pwsh)
      version=$("${probe[@]}" -NoLogo -NoProfile -NonInteractive -Command \
        '$v = $PSVersionTable.PSVersion; "$($v.Major).$($v.Minor)"') || return 1
      [[ $version =~ ^([1-9][0-9]{0,9})\.(0|[1-9][0-9]{0,9})$ ]] || return 1
      (( BASH_REMATCH[1] > 7 || (BASH_REMATCH[1] == 7 && BASH_REMATCH[2] >= 7) ))
      ;;
  esac
}

extract_package() {
  local name=$1 version=$2 arch=$3 expected actual identity files
  expected=$(apt-cache show "$name=$version" | awk -v pkg="$name" -v ver="$version" -v arch="$arch" '
    /^$/ { ended = 1; next }
    ended || (/^(Package|Version|Architecture|SHA256):/ && NF != 2) { exit 1 }
    /^Package:/      { packages++; p = $2 }
    /^Version:/      { versions++; v = $2 }
    /^Architecture:/ { architectures++; a = $2 }
    /^SHA256:/       { hashes++; hash = $2 }
    END {
      if (packages == 1 && versions == 1 && architectures == 1 && hashes == 1 &&
          p == pkg && v == ver && a == arch) print hash
    }') && [[ $expected =~ ^[0-9a-f]{64}$ ]] ||
    fail "missing or ambiguous APT metadata for $name=$version ($arch); install the shell on PATH"

  apt-get -o APT::Get::AllowUnauthenticated=false download "$name=$version" >&2 ||
    fail "cannot download $name=$version from configured APT sources; install the shell on PATH"
  files=(./*.deb)
  [[ ${#files[@]} == 1 && -f ${files[0]} && ! -L ${files[0]} ]] ||
    fail "expected one downloaded package for $name"
  actual=$(sha256sum < "${files[0]}")
  [[ ${actual%% *} == "$expected" ]] || fail "SHA256 mismatch for $name=$version"
  identity=$(dpkg-deb -f "${files[0]}" Package Version Architecture) ||
    fail "cannot read $name=$version; check dpkg-deb and the configured APT sources"
  [[ $identity == "Package: $name"$'\n'"Version: $version"$'\n'"Architecture: $arch" ]] ||
    fail "unexpected package identity for $name=$version ($arch)"
  printf 'Verified %s=%s (%s) SHA256 %s\n' "$name" "$version" "$arch" "$expected" >&2
  dpkg-deb -x "${files[0]}" "$work/stage/root"
  rm -- "${files[0]}"
}

prepare_shell() {
  local stage=$work/stage
  case $1 in
    fish)
      extract_package fish 3.3.1+ds-3 amd64
      extract_package fish-common 3.3.1+ds-3 all
      ln -s ../etc "$stage/root/usr/etc"
      ln -s ../root/usr/bin/fish "$stage/bin/fish"
      ;;
    zsh)
      extract_package zsh 5.8.1-1 amd64
      extract_package zsh-common 5.8.1-1 all
      cat > "$stage/bin/zsh" <<'SH'
#!/bin/sh
root=${0%/bin/zsh}/root
export TEST_ZDOTDIR=${ZDOTDIR:-$HOME} ZDOTDIR=$root
exec "$root/bin/zsh" "$@"
SH
      chmod 700 "$stage/bin/zsh"
      cat > "$stage/root/.zshenv" <<'ZSH'
module_path=("$ZDOTDIR"/usr/lib/x86_64-linux-gnu/zsh/*(/) $module_path)
fpath=("$ZDOTDIR"/usr/share/zsh/functions/**/*(/) $fpath)
export ZDOTDIR=$TEST_ZDOTDIR
unset TEST_ZDOTDIR
ZSH
      ;;
    pwsh)
      extract_package powershell 7.7.1-1.deb amd64
      ln -s ../root/opt/microsoft/powershell/7/pwsh "$stage/bin/pwsh"
      ;;
  esac
}

hash_tree() {
  tar --sort=name -C "$1" -cf - bin root | sha256sum
}

missing=()
target=$cache/v1
for shell in fish zsh pwsh; do
  if ! probe_shell "$shell" 2>/dev/null; then
    missing+=("$shell")
    target+=-$shell
  fi
done

if [[ -e $target || -L $target ]]; then
  [[ ! -L $target && -d $target && -O $target && $(stat -c %a "$target") == 700 &&
     -f $target/digest && ! -L $target/digest && -d $target/bin && ! -L $target/bin ]] &&
    digest=$(hash_tree "$target") && [[ $digest == "$(< "$target/digest")" ]] ||
    fail "unsafe or changed cache; inspect and move aside $target before retrying"
  ready=$target
else
  ready=$work/stage
  mkdir "$ready" "$ready/bin" "$ready/root"
  cd "$work"
  if (( ${#missing[@]} )); then
    [[ $(uname -sm) == 'Linux x86_64' ]] && grep -qx ID=ubuntu /etc/os-release &&
      grep -qx 'VERSION_ID="22.04"' /etc/os-release ||
      fail "install ${missing[*]} on PATH (Zsh with zpty, PowerShell 7.7+); APT fallback requires Ubuntu 22.04 amd64"
    for shell in "${missing[@]}"; do
      prepare_shell "$shell"
    done
  fi
fi

for shell in "${missing[@]}"; do
  PATH="$ready/bin:$PATH" probe_shell "$shell" ||
    fail "cannot run $shell from cache; check runtime libraries or install on PATH (PowerShell 7.7+, Zsh with zpty)"
done
if [[ $ready != "$target" ]]; then
  hash_tree "$ready" > "$ready/digest"
  mv -T "$ready" "$target"
fi
printf '%s\n' "$target/bin"
