#!/bin/sh
# Measures the panel, about 40 seconds.
cd /mnt/us/typewriter || exit 1
exec >check.txt 2>&1
killall -STOP awesome
./typewriter --bench
echo "ended with $?"
killall -CONT awesome
lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home
sync
