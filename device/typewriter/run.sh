#!/bin/sh
# Starts the typewriter and puts the Kindle back as it was afterwards.
# Nothing here writes to the system partition.
cd /mnt/us/typewriter || exit 1
if [ -f pid ] && grep -q typewriter/run.sh "/proc/$(cat pid)/cmdline" 2>/dev/null; then
    exit 0
fi
echo $$ >pid
for f in run.log pair.log latency.txt; do [ -f $f ] && mv $f old-$f; done
exec >run.log 2>&1
GOVERNOR=/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor
OLD_GOVERNOR=$(cat $GOVERNOR 2>/dev/null)
BLUETOOTH_WAS=$(lipc-get-prop com.lab126.btfd BTstate)
echo "bluetooth state was $BLUETOOTH_WAS"

finish() {
    trap - EXIT INT TERM HUP
    [ -n "$PAIRING" ] && kill "$PAIRING" 2>/dev/null
    [ -n "$OLD_GOVERNOR" ] && echo "$OLD_GOVERNOR" >$GOVERNOR
    killall -CONT awesome 2>/dev/null
    lipc-set-prop com.lab126.powerd preventScreenSaver 0
    [ "$BLUETOOTH_WAS" = 0 ] && lipc-set-prop com.lab126.btfd BTenable 0:1
    lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home
    rm -f pid
    sync
}
trap finish EXIT
trap 'exit 1' INT TERM HUP

# The Bluetooth service makes the keyboard through /dev/uhid, which only root
# may open by default. This is undone by a reboot.
chgrp bluetooth /dev/uhid && chmod 660 /dev/uhid
ls -l /dev/uhid

lipc-set-prop com.lab126.powerd preventScreenSaver 1
echo performance >$GOVERNOR 2>/dev/null
# Paused, the window manager can't draw over the page.
killall -STOP awesome 2>/dev/null

sh pair.sh >pair.log 2>&1 &
PAIRING=$!

./typewriter --paired-file paired --message "Waiting for the keyboard.\n\nOpen Kindle keyboard on the laptop, and accept the pairing there.\n\nStill waiting after 30 seconds? Turn on Bluetooth in the Kindle's settings.\n\nTap anywhere to close." "$@"
echo "typewriter ended with $?"
