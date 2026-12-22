#!/bin/sh
# Emits fake shell-integration marks: three "commands" with output.
# Expect three amber prompt marks in the scrollbar, Ctrl+Shift+Up/Down to jump
# between them, and Ctrl+Shift+O to copy "output 3, line 1..3".
for n in 1 2 3; do
  printf '\033]7;file://%s/tmp/marks-%s\a' "$(hostname)" "$n"
  printf '\033]133;A\a$ \033]133;B\aecho %s\n\033]133;C\a' "$n"
  i=1; while [ $i -le 3 ]; do printf 'output %s, line %s\n' "$n" "$i"; i=$((i+1)); done
  printf '\033]133;D;0\a'
  j=0; while [ $j -lt 20 ]; do printf '\n'; j=$((j+1)); done
done
