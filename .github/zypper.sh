#!/bin/bash
# Installs packages on openSUSE. Its servers are sometimes half updated, so it tries three times.
for try in 1 2 3; do
  zypper -n install "$@" && exit 0
  code=$?
  [ "$try" = 3 ] && exit "$code"
  sleep 60
  zypper -n refresh --force
done
