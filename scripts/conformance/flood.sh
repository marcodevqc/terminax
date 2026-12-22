#!/bin/sh
# Throughput check: 100 MB of mixed text. The UI must stay responsive,
# and Ctrl+C must stop it within 200 ms. Compare the time with your native terminal.
time (head -c 100000000 /dev/urandom | base64 -w 120)
