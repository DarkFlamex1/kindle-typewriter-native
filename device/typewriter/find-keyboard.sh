#!/bin/sh
# Turns Bluetooth on if it is off, then starts the helper that finds and pairs
# keyboards. The app runs this while its list of keyboards is open.
state() { lipc-get-prop com.lab126.btfd BTstate; }
is_off() { case "$(state)" in '' | 0) return 0 ;; esac; return 1; }
date >&2
LOG=/var/log/messages
START=$(wc -l <$LOG)
if is_off; then
    lipc-set-prop com.lab126.btfd BTenable 1:1 >&2
    for i in 1 2 3 4 5 6 7 8; do is_off && sleep 1; done
fi
if is_off; then
    echo "error Turn on Bluetooth in the Kindle's settings"
    exit 1
fi
./typewriter-bluetooth
echo "== service log" >&2
tail -n "+$START" $LOG | grep -iE 'typewriter-bluetooth|btmanagerd|acsbtfd' | tail -n 5000 >&2
