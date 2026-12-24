#!/usr/bin/env bash
# Every check there is, in about two minutes. Nothing is ever printed.
#   bash tests/run.sh
# The parts can also be run by themselves: see the README, "Tests".
set -uo pipefail
cd "$(dirname "$0")/.."
OUT=target/ui-tests
mkdir -p "$OUT"
FAILED=0
part() { # name, command...
  local name=$1; shift
  if "$@" > "$OUT/$name.log" 2>&1; then echo "ok   $name"; else echo "FAIL $name: see $OUT/$name.log"; FAILED=1; fi
  grep -E '^test result|scenarios passed|^ok   [0-9]+ commands|^FAIL|panicked at' "$OUT/$name.log" | sed 's/^/     /'
}
part commands tests/commands.py
part core cargo test -p printery-core --lib
part colours cargo test --release -p printery-core --test colorsync -- --nocapture
part airprint cargo test --release -p printery-core --test airprint
part driver cargo test --release -p printery-core --test epson_driver -- --nocapture
part interface tests/ui/run.py
exit $FAILED
