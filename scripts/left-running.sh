#!/usr/bin/env bash
# Fails when GIMP, Inkscape or a sumi daemon is still running, as the end-to-end tests must leave none.
sleep 3
left=$(ps -axww -o pid=,stat=,command= | grep -E 'gimp-console|Inkscape.app/Contents/MacOS/inkscape|sumi (daemon|--daemon)|python-eval' | grep -v grep | grep -v ' Z' || true)
if [ -n "$left" ]; then
  echo "still running:"
  echo "$left"
  exit 1
fi
echo "nothing left running"
