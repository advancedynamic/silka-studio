#!/usr/bin/env bash
# Builds the player for every system the Studio can make applications for.
#
#   scripts/build-runtimes.sh                      all six targets
#   scripts/build-runtimes.sh mac-arm64 linux-x64  only these
#   scripts/build-runtimes.sh --self-test all      also run what can run here
#
# Results: runtimes/<target>/silka-player[.exe] and runtimes/SHA256SUMS.
#
# What each system can build:
#   macOS    everything: Mac targets with cargo, Windows with cargo-xwin and
#            Homebrew's llvm, lld and ninja, Linux with Docker
#   Linux    the Linux targets, with Docker
#   Windows  the Windows targets, with Visual Studio, LLVM and Git Bash
#
# cargo-xwin downloads Microsoft's CRT and Windows SDK on first use, without
# asking. Using them means accepting Microsoft's licence terms:
# https://go.microsoft.com/fwlink/?LinkId=2086102
#
# Variables, all optional:
#   PLAYER_DIR        folder with the Cargo.toml to build (this repository)
#   PLAYER_PACKAGE    package name (studio-runtime)
#   PLAYER_BIN        binary name (silka-player)
#   PLAYER_PROFILE    cargo profile (release)
#   PLAYER_FEATURES   cargo features, comma-separated (none)
#   RUNTIMES_DIR      where results go (runtimes/ in this repository)
#   CARGO_TARGET_DIR  build folder for the Mac and Windows targets
#                     (target/players, so it never waits for a cargo command
#                     that is using target/)
#   CARGO_BUILD_JOBS  parallel compilers, also inside Docker
#
# Written for bash 3.2, the version macOS has.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
PLAYER_DIR="$(cd "${PLAYER_DIR:-$REPO}" && pwd -P)"
PLAYER_PACKAGE="${PLAYER_PACKAGE:-studio-runtime}"
PLAYER_BIN="${PLAYER_BIN:-silka-player}"
PLAYER_PROFILE="${PLAYER_PROFILE:-release}"
PLAYER_FEATURES="${PLAYER_FEATURES:-}"
RUNTIMES_DIR="${RUNTIMES_DIR:-$REPO/runtimes}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PLAYER_DIR/target/players}"

ALL="mac-arm64 mac-x64 windows-x64 windows-arm64 linux-x64 linux-arm64"

# The oldest systems a player runs on. Info.plist and the .deb must agree.
export MACOSX_DEPLOYMENT_TARGET=11.0
MAX_GLIBC=2.31

say() { printf '\n== %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "$1 is missing. $2"; }

usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed -e '$d' -e 's/^# \{0,1\}//'; }

triple_of() {
  case "$1" in
    mac-arm64) echo aarch64-apple-darwin ;;
    mac-x64) echo x86_64-apple-darwin ;;
    windows-x64) echo x86_64-pc-windows-msvc ;;
    windows-arm64) echo aarch64-pc-windows-msvc ;;
    linux-x64) echo x86_64-unknown-linux-gnu ;;
    linux-arm64) echo aarch64-unknown-linux-gnu ;;
    *) die "unknown target '$1'. Use one of: $ALL" ;;
  esac
}

exe_of() { case "$1" in windows-*) echo .exe ;; esac; }

# Cargo calls the output folder of the dev profile "debug".
profile_dir() { if [ "$PLAYER_PROFILE" = dev ]; then echo debug; else echo "$PLAYER_PROFILE"; fi; }

# Git Bash marks binary files with a star; every system should write the same.
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$@"; else shasum -a 256 "$@"; fi |
    sed "s/ \*/  /"
}

# The workspace folders the build reads: this one, and those of path
# dependencies such as a silka checkout next to it. With silka as a git
# dependency only this one is left.
source_roots() {
  printf '%s\n' "$PLAYER_DIR"
  (cd "$PLAYER_DIR" && cargo tree --locked --package "$PLAYER_PACKAGE" --target all --edges all \
    --prefix none --format '{p}') |
    sed -n 's/^[^ ]* v[^ ]* .*(\(\/[^)]*\)).*$/\1/p' | sort -u |
    while IFS= read -r folder; do
      dirname "$(cargo locate-project --workspace --message-format plain \
        --manifest-path "$folder/Cargo.toml")"
    done | sort -u | grep -Fxv "$PLAYER_DIR" || true
}

# Compiler flags for one triple, in the form cargo splits on 0x1f so that
# folders with spaces work. This variable wins over RUSTFLAGS, which would
# otherwise silently drop the static CRT.
rust_flags() {
  local flags="" root sep=$'\x1f'
  case "$1" in
    # Without this a player needs the Visual C++ redistributable installed.
    *-pc-windows-msvc) flags="-Ctarget-feature=+crt-static" ;;
  esac
  # Panic messages contain source paths. Shipped players should not carry the
  # name of whoever built them.
  if [ "$HOST" != windows ]; then
    flags="${flags:+$flags$sep}--remap-path-prefix=$HOME=/home"
    while IFS= read -r root; do
      flags="$flags$sep--remap-path-prefix=$root=/src/$(basename "$root")"
    done <<<"$ROOTS"
  fi
  printf '%s' "$flags"
}

cargo_args() { # triple
  printf '%s\n' --locked --package "$PLAYER_PACKAGE" --bin "$PLAYER_BIN" \
    --profile "$PLAYER_PROFILE" --target "$1"
  if [ -n "$PLAYER_FEATURES" ]; then printf '%s\n' --features "$PLAYER_FEATURES"; fi
}

read_args() { # triple -> ARGS
  ARGS=()
  while IFS= read -r arg; do ARGS+=("$arg"); done < <(cargo_args "$1")
}

need_rust_target() {
  local installed
  installed="$(cd "$PLAYER_DIR" && rustup target list --installed)"
  grep -qx "$1" <<<"$installed" ||
    die "Rust cannot build for $1 yet. Run: rustup target add $1"
}

publish() { # target source
  local folder="$RUNTIMES_DIR/$1" name
  name="silka-player$(exe_of "$1")"
  mkdir -p "$folder"
  # Copied next to its place and renamed, so a Studio that is reading the old
  # file never sees half of the new one.
  cp "$2" "$folder/.$name.new"
  chmod 755 "$folder/.$name.new"
  mv -f "$folder/.$name.new" "$folder/$name"
}

# --- macOS ------------------------------------------------------------------

build_mac() { # target
  local triple
  triple="$(triple_of "$1")"
  [ "$HOST" = macos ] || die "$1 can only be built on a Mac"
  need_rust_target "$triple"
  read_args "$triple"
  (cd "$PLAYER_DIR" && CARGO_ENCODED_RUSTFLAGS="$(rust_flags "$triple")" cargo build "${ARGS[@]}")
  publish "$1" "$CARGO_TARGET_DIR/$triple/$(profile_dir)/$PLAYER_BIN"
}

check_mac() { # target file
  local foreign
  foreign="$(otool -L "$2" | sed 1d | awk '{print $1}' | grep -Ev '^(/usr/lib|/System/Library)/' || true)"
  [ -z "$foreign" ] || die "$1 needs libraries a Mac does not have: $foreign"
  echo "architecture: $(lipo -archs "$2")"
  echo "oldest macOS: $(xcrun vtool -show-build "$2" | awk '$1 == "minos" || $1 == "version" {print $2; exit}')"
}

run_mac() { # target file
  if [ "$1" = mac-arm64 ]; then
    [ "$(uname -m)" = arm64 ] || { echo "self-test: skipped, this Mac has an Intel processor"; return; }
    "$2" --self-test
  elif arch -x86_64 /usr/bin/true 2>/dev/null; then
    arch -x86_64 "$2" --self-test
  else
    echo "self-test: skipped, Rosetta is not installed"
  fi
}

# --- Windows ----------------------------------------------------------------

llvm_bin() {
  local folder
  for folder in "$(brew --prefix llvm 2>/dev/null || true)/bin" "/c/Program Files/LLVM/bin"; do
    if [ -x "$folder/llvm-readobj" ] || [ -x "$folder/llvm-readobj.exe" ]; then
      echo "$folder"
      return
    fi
  done
  if command -v llvm-readobj >/dev/null 2>&1; then dirname "$(command -v llvm-readobj)"; fi
}

build_windows() { # target
  local triple
  triple="$(triple_of "$1")"
  need_rust_target "$triple"
  read_args "$triple"
  case "$HOST" in
    windows)
      # The assembly in aws-lc for ARM is not understood by Microsoft's cl.
      if [ "$1" = windows-arm64 ]; then export CC_aarch64_pc_windows_msvc=clang-cl; fi
      (cd "$PLAYER_DIR" && PATH="$(llvm_bin):$PATH" \
        CARGO_ENCODED_RUSTFLAGS="$(rust_flags "$triple")" cargo build "${ARGS[@]}")
      ;;
    macos)
      need cargo-xwin "Run: cargo install cargo-xwin --locked"
      need lld-link "Run: brew install lld"
      need ninja "Run: brew install ninja"
      [ -n "$(llvm_bin)" ] || die "clang for Windows is missing. Run: brew install llvm"
      # The C code of aws-lc records its paths too; see rust_flags.
      (cd "$PLAYER_DIR" && PATH="$(llvm_bin):$PATH" \
        TARGET_CFLAGS="/clang:-ffile-prefix-map=$HOME=/home" \
        CARGO_ENCODED_RUSTFLAGS="$(rust_flags "$triple")" cargo xwin build "${ARGS[@]}")
      ;;
    *) die "$1 can only be built on Windows or a Mac" ;;
  esac
  publish "$1" "$CARGO_TARGET_DIR/$triple/$(profile_dir)/$PLAYER_BIN.exe"
}

check_windows() { # target file
  local tool headers imports resources dlls machine
  tool="$(llvm_bin)/llvm-readobj"
  "$tool" --version >/dev/null 2>&1 || die "llvm-readobj is missing, so $1 cannot be checked. Install LLVM."
  resources="$("$tool" --coff-resources "$2")"
  headers="$("$tool" --file-headers "$2")"
  imports="$("$tool" --coff-imports "$2")"
  dlls="$(awk '$1 == "Name:" {print tolower($2)}' <<<"$imports" | sort -u)"
  case "$1" in windows-x64) machine=AMD64 ;; *) machine=ARM64 ;; esac

  grep -q "IMAGE_FILE_MACHINE_$machine " <<<"$headers" || die "$1 was built for another processor"
  grep -q IMAGE_SUBSYSTEM_WINDOWS_GUI <<<"$headers" ||
    die "$1 would open a console window: the program lacks windows_subsystem = \"windows\""
  if grep -E '^(vcruntime|msvcp|ucrtbase|api-ms-win-crt-)' <<<"$dlls"; then
    die "$1 needs the Visual C++ redistributable: the CRT was not linked statically"
  fi
  # Only version 6 of comctl32 has this function, and Windows loads version 6
  # only for programs whose manifest asks for it. Others fail to start.
  if grep -q TaskDialogIndirect <<<"$imports" && ! grep -q MANIFEST <<<"$resources"; then
    die "$1 imports TaskDialogIndirect but has no manifest, so it would not start"
  fi
  echo "processor: $machine, no console, static CRT"
  echo "libraries: $(tr '\n' ' ' <<<"$dlls")"
}

run_windows() { # target file
  local here=x64
  if [ "$HOST" != windows ]; then
    echo "self-test: skipped, needs Windows"
    return
  fi
  case "${PROCESSOR_ARCHITEW6432:-${PROCESSOR_ARCHITECTURE:-}}" in ARM64) here=arm64 ;; esac
  if [ "$1" = windows-arm64 ] && [ "$here" != arm64 ]; then
    echo "self-test: skipped, needs an ARM processor"
    return
  fi
  # A program without a console may print nothing; its exit code counts.
  "$2" --self-test
  echo "exit code 0"
}

# --- Linux ------------------------------------------------------------------

linux_image() { # target -> IMAGE
  local arch=amd64 rust log
  if [ "$1" = linux-arm64 ]; then arch=arm64; fi
  # The compiler version used on this machine, so all targets match.
  rust="$(cd "$PLAYER_DIR" && rustc --version | awk '{print $2}')"
  IMAGE="silka-studio-linux-$arch:$rust"
  log="$CARGO_TARGET_DIR/linux-image-$arch.log"
  mkdir -p "$CARGO_TARGET_DIR"
  echo "preparing the Linux image $IMAGE (a few minutes the first time)"
  docker build --quiet --build-arg "FOR_ARCH=$arch" --build-arg "RUST_VERSION=$rust" \
    --tag "$IMAGE" "$REPO/scripts/linux" >"$log" 2>&1 || {
    tail -40 "$log" >&2
    die "the Linux image could not be built; the full log is $log"
  }
}

build_linux() { # target
  local triple root mounts=() git_db="${CARGO_HOME:-$HOME/.cargo}/git/db"
  triple="$(triple_of "$1")"
  need docker "Install Docker Desktop and start it."
  docker info >/dev/null 2>&1 || die "Docker is installed but not running"
  linux_image "$1"
  read_args "$triple"

  # Sources keep their paths, so path dependencies resolve unchanged, and are
  # read-only, so a build cannot change them.
  while IFS= read -r root; do
    mounts+=(--volume "$root:$root:ro")
  done <<<"$ROOTS"
  # Git dependencies are fetched here, where credentials may exist, and copied.
  if grep -q '"git+' "$PLAYER_DIR/Cargo.lock"; then
    (cd "$PLAYER_DIR" && cargo fetch --locked)
    mounts+=(--volume "$git_db:/host-git-db:ro")
  fi

  # shellcheck disable=SC2016 # expanded inside the container
  docker run --rm \
    ${mounts[@]+"${mounts[@]}"} \
    --volume silka-studio-cargo-registry:/usr/local/cargo/registry \
    --volume silka-studio-cargo-git:/usr/local/cargo/git \
    --volume "silka-studio-target-$1:/target" \
    --env CARGO_TARGET_DIR=/target \
    --env CARGO_INCREMENTAL=0 \
    --env RUSTUP_TOOLCHAIN="${IMAGE##*:}" \
    --env CARGO_ENCODED_RUSTFLAGS="$(rust_flags "$triple")" \
    ${CARGO_BUILD_JOBS:+--env CARGO_BUILD_JOBS="$CARGO_BUILD_JOBS"} \
    --workdir "$PLAYER_DIR" \
    "$IMAGE" bash -euc '
      if [ -d /host-git-db ]; then
        mkdir -p /usr/local/cargo/git/db
        cp -a --no-preserve=ownership /host-git-db/. /usr/local/cargo/git/db/
      fi
      exec cargo build "$@"' bash "${ARGS[@]}"

  mkdir -p "$CARGO_TARGET_DIR"
  # Through a pipe, so the file belongs to the user and not to root.
  docker run --rm --volume "silka-studio-target-$1:/target:ro" "$IMAGE" \
    cat "/target/$triple/$(profile_dir)/$PLAYER_BIN" >"$CARGO_TARGET_DIR/$1-player"
  publish "$1" "$CARGO_TARGET_DIR/$1-player"
}

in_linux() { # target file command...
  local folder
  folder="$(cd "$(dirname "$2")" && pwd -P)"
  linux_image "$1" >/dev/null
  shift 2
  docker run --rm --network none --volume "$folder:/player:ro" "$IMAGE" "$@"
}

check_linux() { # target file
  local dump newest
  dump="$(in_linux "$1" "$2" "$(triple_of "$1" | sed 's/-unknown//')-objdump" -p /player/silka-player)"
  newest="$(grep -o 'GLIBC_[0-9.]*' <<<"$dump" | sed 's/GLIBC_//' | sort -t. -k1,1n -k2,2n | tail -1)"
  [ -n "$newest" ] || die "$1 could not be read"
  [ "$(printf '%s\n' "$newest" "$MAX_GLIBC" | sort -t. -k1,1n -k2,2n | tail -1)" = "$MAX_GLIBC" ] ||
    die "$1 needs glibc $newest, newer than $MAX_GLIBC"
  echo "glibc: $newest or newer"
  echo "libraries: $(awk '$1 == "NEEDED" {printf "%s ", $2}' <<<"$dump")"
}

run_linux() { # target file
  # The image holds the libraries of the target's processor. Docker Desktop
  # runs the other processor's programs through emulation.
  in_linux "$1" "$2" /player/silka-player --self-test
}

# --- Main -------------------------------------------------------------------

SELF_TEST=no
TARGETS=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help) usage; exit 0 ;;
    --self-test) SELF_TEST=yes ;;
    all) TARGETS="$ALL" ;;
    -*) die "unknown option '$1'. See --help" ;;
    *) triple_of "$1" >/dev/null; TARGETS="$TARGETS $1" ;;
  esac
  shift
done
TARGETS="${TARGETS:-$ALL}"

case "$(uname -s)" in
  Darwin) HOST=macos ;;
  Linux) HOST=linux ;;
  MINGW* | MSYS* | CYGWIN*) HOST=windows ;;
  *) die "this system cannot build players" ;;
esac

need cargo "Install Rust from https://rustup.rs"
need rustup "Install Rust from https://rustup.rs"

# Writes Cargo.lock when it is missing or old. Every build after this uses
# --locked, so all targets get the same versions.
(cd "$PLAYER_DIR" && cargo metadata --format-version 1 >/dev/null)
if [ "$HOST" = windows ]; then ROOTS="$PLAYER_DIR"; else ROOTS="$(source_roots)"; fi

mkdir -p "$RUNTIMES_DIR"
RUNTIMES_DIR="$(cd "$RUNTIMES_DIR" && pwd -P)"
SUMMARY=""

for target in $TARGETS; do
  say "$target ($(triple_of "$target"))"
  start=$SECONDS
  kind="${target%%-*}"
  "build_$kind" "$target"
  took=$((SECONDS - start))
  file="$RUNTIMES_DIR/$target/silka-player$(exe_of "$target")"
  "check_$kind" "$target" "$file"
  if [ "$SELF_TEST" = yes ]; then "run_$kind" "$target" "$file"; fi
  SUMMARY="$SUMMARY$(printf '%-14s %6s KiB  %4ss' "$target" "$(($(wc -c <"$file") / 1024))" "$took")"$'\n'
done

# Over every player present, including those of earlier runs.
(
  cd "$RUNTIMES_DIR"
  found=()
  for target in $ALL; do
    file="$target/silka-player$(exe_of "$target")"
    if [ -f "$file" ]; then found+=("$file"); fi
  done
  sha256 "${found[@]}" >.SHA256SUMS.new
  mv -f .SHA256SUMS.new SHA256SUMS
)

say "players in $RUNTIMES_DIR"
printf '%s' "$SUMMARY"
