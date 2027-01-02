#!/bin/sh
# Runs rmlx and starts it again while it exits with 3 (/restart). Any other code is passed on, so a crash is never
# retried in a loop.
cd "$(dirname "$0")" || exit 1
while :; do
    ./rmlx "$@"
    code=$?
    [ "$code" -eq 3 ] || exit "$code"
    sleep 1
done
