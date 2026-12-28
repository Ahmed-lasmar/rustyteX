#!/bin/bash
# Runs a command. If it fails, the end of what it wrote becomes an annotation, which can be read
# without signing in.
set -o pipefail
log=$(mktemp)
"$@" 2>&1 | tee "$log" && exit 0
code=$?
# Only bash here: a fresh system may have neither sed nor awk.
text=$(tail -c 16000 "$log")
text=${text//$'\r'/}
text=${text//\%/%25}
text=${text//$'\n'/%0A}
echo "::error title=$(basename "$1")::$text"
exit $code
