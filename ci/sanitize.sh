#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
inc="${PLANTBENCH_INCLUDE:-$here/../plantbench/include}"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
cc="${CLANG:-clang}"
cxx="${CLANGXX:-clang++}"
san=(-fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer)
"$cc" -std=c99 -Wall -Wextra -pedantic -Werror -O1 -g "${san[@]}" -c "$here/core/clockmend_core.c" -o "$out/core.o"
"$cxx" -std=c++17 -Wall -Wextra -pedantic -Werror -O1 -g "${san[@]}" -I"$inc" -c "$here/ml/clockmend_ml.cpp" -o "$out/ml.o"
"$cxx" -std=c++17 -Wall -Wextra -pedantic -Werror -O1 -g "${san[@]}" -c "$here/tests/kernel_test.cpp" -o "$out/test.o"
"$cxx" "${san[@]}" "$out/core.o" "$out/ml.o" "$out/test.o" -o "$out/kernel_test"
ASAN_OPTIONS=detect_leaks=1:abort_on_error=0 UBSAN_OPTIONS=print_stacktrace=1 "$out/kernel_test"
