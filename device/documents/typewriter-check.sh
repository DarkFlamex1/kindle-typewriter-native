#!/bin/sh
# Name: Typewriter check
# Author: kindle-typewriter
# DontUseFBInk
nohup setsid sh -c 'sleep 1; sh /mnt/us/typewriter/check.sh' >/dev/null 2>&1 &
