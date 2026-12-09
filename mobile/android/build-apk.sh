#!/usr/bin/env bash
# Template of a module's `mobile/android/build-apk.sh` (copied verbatim into each module repository).
#
#   bash mobile/android/build-apk.sh [cargo apk build arguments]      e.g.  --target aarch64-linux-android [--release]
#
# A module depends on core by git tag and has no core checkout. This wrapper asks cargo where it fetched the
# `kubuno-mobile-shell-android` crate (`cargo metadata`: ~/.cargo/git/checkouts/...), then runs that crate's
# `java/build-apk.sh` from the module's Android crate. That script builds the Java glue (KubunoActivity -> classes.dex),
# runs `cargo apk build` and adds the dex to the APK. Needs the shell tag to contain the glue (mobile-v0.1.3-alpha+).
#
# Environment: KUBUNO_SHELL_DIR overrides the discovery (a core checkout's shell crate);
# KUBUNO_METADATA_ARGS is passed to `cargo metadata` (e.g. a --config patch used for local tests).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
crate="$(ls -d "$here"/kubuno-*-mobile-android 2>/dev/null | head -n 1)"
[ -n "$crate" ] || { echo "build-apk: no kubuno-*-mobile-android crate next to $0" >&2; exit 1; }
cd "$crate"

shell="${KUBUNO_SHELL_DIR:-}"
if [ -z "$shell" ]; then
  # shellcheck disable=SC2086
  manifest="$(cargo metadata --format-version 1 ${KUBUNO_METADATA_ARGS:-} \
    | grep -oE '"manifest_path":"[^"]*kubuno-mobile-shell-android(/|\\\\)Cargo\.toml"' | head -n 1 \
    | sed 's/^"manifest_path":"//; s/"$//; s/\\\\/\//g')"
  [ -n "$manifest" ] || { echo "build-apk: cargo metadata does not list kubuno-mobile-shell-android" >&2; exit 1; }
  shell="$(dirname "$manifest")"
fi
script="$shell/java/build-apk.sh"
[ -f "$script" ] || { echo "build-apk: $script not found - the pinned core tag predates the Java glue (needs mobile-v0.1.3-alpha or later)" >&2; exit 1; }
exec bash "$script" "$@"
