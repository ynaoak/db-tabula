#!/usr/bin/env bash
# Rebuild the Rust→WASM core into packages/core-wasm/pkg.
#
#   scripts/build-wasm.sh [--dev] [--check]
#
# This is the single definition of how pkg/ is produced. Everything that needs
# the WASM core — the root `build:wasm` script, the devcontainer, docker
# compose, CI — calls this rather than spelling out its own wasm-pack line, so
# there is exactly one place the build can drift.
#
# It always runs wasm-pack. An earlier version skipped the build when
# pkg/core_wasm_bg.wasm already existed, which is the one behaviour a
# regeneration command must not have: pkg/ is committed for local-dev
# convenience, so "the file is there" says nothing about whether it matches
# the Rust it was built from, and the skip turned an out-of-date core into a
# silent success.
#
# --check is the other half of that. It recomputes the hash of the crate
# sources and compares it with the stamp written at build time, failing if the
# committed pkg/ was built from different code. It needs neither Rust nor
# wasm-pack, so it is cheap enough to gate every CI job and works on
# Node-only build images.
#
# --dev builds the debug profile: far faster to compile, much larger and
# slower to run. Use it while iterating on Rust, never for anything shipped.
#
# Written to POSIX sh rather than bash. `pnpm build:wasm` invokes it as
# `bash scripts/build-wasm.sh`, but "bash" is not always the bash you expect —
# a shell that rejects `set -o pipefail` aborts the whole script on line one,
# which is how this used to fail for `pnpm build:all`. Nothing here needs a
# bash feature, so nothing here uses one.
set -eu

# `pipefail` is not in POSIX. Turn it on where the shell has it — and, since
# it may be absent, no pipeline below relies on it: each one either ends in the
# command whose status matters, or has its stages split into variables that are
# checked individually.
if (set -o pipefail) 2>/dev/null; then
  set -o pipefail
fi

# `$0` rather than `${BASH_SOURCE[0]}`: the array form is a bashism, and the
# two differ only when a script is *sourced*, which nothing does with this one.
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

CRATE="packages/core-wasm"
PKG="$CRATE/pkg"
STAMP="$PKG/.build-stamp"
# The npm name the pnpm workspace links against. wasm-pack writes the crate
# name (`core-wasm`) into pkg/package.json and offers no way to override it,
# so the build rewrites it — without this, `@db-tabula/core-wasm` does not
# resolve and apps/web fails to typecheck.
NPM_NAME="@db-tabula/core-wasm"

PROFILE="release"
MODE="build"

while [ $# -gt 0 ]; do
  case "$1" in
    --dev)     PROFILE="dev"; shift ;;
    --check)   MODE="check"; shift ;;
    -h|--help) sed -n '2,25p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# SHA-256 of stdin, as bare hex.
#
# `sha256sum` is GNU; macOS ships `shasum` instead, and a stripped container
# may have only `openssl`. All three print the same digest, so which one is
# present changes nothing about the stamp.
#
# Resolved once, at startup, rather than per call: inside `$(...)` an `exit`
# only leaves the subshell, so a per-call check reported a missing hasher once
# for every file it tried to read.
# Each strips the digest with parameter expansion rather than piping through
# `cut`/`sed`: without `pipefail` a pipeline reports only its last command, so
# a hasher that failed would be reported as success by the `cut` that follows.
if command -v sha256sum >/dev/null 2>&1; then
  sha256() { out=$(sha256sum) || return 1; printf "%s\n" "${out%% *}"; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { out=$(shasum -a 256) || return 1; printf "%s\n" "${out%% *}"; }
elif command -v openssl >/dev/null 2>&1; then
  sha256() { out=$(openssl dgst -sha256) || return 1; printf "%s\n" "${out##*= }"; }
else
  echo "need one of sha256sum, shasum or openssl to checksum pkg/" >&2
  exit 1
fi

# A hash of everything that determines the WASM output: the crate manifest,
# every source file, and the workspace lockfile that pins the dependency
# versions compiled into it.
#
# Deliberately NOT hashed: the Rust and wasm-pack versions. They do change the
# bytes, but a developer and CI routinely sit on different toolchains, and
# failing the check for that would train everyone to ignore it. What the check
# is for is "someone edited the Rust and did not rerun this script".
source_hash() {
  # `find` runs on its own rather than piped into `sort`: a pipeline without
  # `pipefail` reports only its last command, so a missing crate directory
  # would otherwise hash to a well-formed digest over a short list.
  _list=$(find "$CRATE/Cargo.toml" "$CRATE/src" -type f) || return 1
  # Newline-delimited, and `LC_ALL=C` for an order that does not move with the
  # locale. `sort -z` would be tidier but is a GNU extension BSD sort lacks;
  # a Rust source path cannot contain a newline, so this is equivalent here.
  _list=$(printf "%s\n" "$_list" | LC_ALL=C sort)

  # Built into a variable first. A `while` loop on the left of a pipe runs in a
  # subshell, so a failure inside it could not stop the hash being taken over a
  # partial list — which is the one thing this function must never do quietly.
  # Fed by a here-document, the loop runs in this shell and can return.
  _body=$(
    while IFS= read -r _file; do
      [ -n "$_file" ] || continue
      _h=$(sha256 < "$_file") || exit 1
      printf "%s  %s\n" "$_h" "$_file"
    done <<EOF
$_list
EOF
    _h=$(sha256 < Cargo.lock) || exit 1
    printf "%s  Cargo.lock\n" "$_h"
  ) || return 1

  printf "%s\n" "$_body" | sha256
}


if [ "$MODE" = "check" ]; then
  if [ ! -f "$STAMP" ]; then
    echo "no build stamp at $STAMP — run: pnpm build:wasm" >&2
    exit 1
  fi
  want="$(source_hash)"
  have="$(cat "$STAMP")"
  if [ "$want" != "$have" ]; then
    echo "$PKG is stale: built from $have, sources now hash to $want" >&2
    echo "run: pnpm build:wasm  (and commit the regenerated pkg/)" >&2
    exit 1
  fi
  echo "$PKG matches the crate sources"
  exit 0
fi

if ! command -v wasm-pack >/dev/null 2>&1; then
  echo "wasm-pack not found. Install it with:" >&2
  echo "  cargo install wasm-pack" >&2
  echo "and add the target: rustup target add wasm32-unknown-unknown" >&2
  exit 1
fi

echo "==> wasm-pack build ($PROFILE)"
if [ "$PROFILE" = "dev" ]; then
  wasm-pack build "$CRATE" --dev --out-dir pkg --target web --out-name core_wasm
else
  wasm-pack build "$CRATE" --out-dir pkg --target web --out-name core_wasm
fi

echo "==> naming the package $NPM_NAME"
NPM_NAME="$NPM_NAME" node -e '
  const fs = require("fs");
  const path = process.argv[1];
  const p = JSON.parse(fs.readFileSync(path, "utf8"));
  p.name = process.env.NPM_NAME;
  fs.writeFileSync(path, JSON.stringify(p, null, 2) + "\n");
' "$PKG/package.json"

# wasm-pack drops a `.gitignore` containing `*` into its output directory. That
# suits a pkg/ that is never committed; here it hides any newly emitted file
# (a `snippets/` directory, say) from `git status`, so the next person commits
# a pkg/ that is missing pieces. Removing it puts pkg/ back under the repo's
# own ignore rules.
rm -f "$PKG/.gitignore"

# Written last, so an interrupted build leaves a stamp that fails --check
# rather than one that wrongly passes it.
source_hash > "$STAMP"
echo "==> wrote $STAMP"

# The dev profile is not what gets shipped, so do not let it masquerade as a
# current release build.
if [ "$PROFILE" = "dev" ]; then
  echo "note: debug profile — rerun without --dev before committing pkg/" >&2
fi
