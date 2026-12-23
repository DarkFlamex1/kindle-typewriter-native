#!/bin/sh
# Builds the Bluetooth helper: build.sh OUT        for the Kindle
#                              build.sh --host OUT for this computer, for tests
# Needs clang and lld. No Kindle toolchain: the libraries it links against are
# empty stand-ins with the right names, and the real ones are on the Kindle.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
FLAGS="-std=gnu11 -O2 -Wall -Wextra -fno-builtin -fno-stack-protector"
if [ "$1" = --host ]; then
    exec clang $FLAGS -o "$2" "$HERE/helper.c" -ldl
fi
TEMP=$(mktemp -d)
trap 'rm -rf "$TEMP"' EXIT
ARM="--target=armv7-linux-gnueabihf -mfpu=vfpv3-d16 -mfloat-abi=hard -marm -fno-pic -ffreestanding"
stand_in() { # name, functions
    for F in $2; do echo "void $F(void) {}"; done >"$TEMP/$1.c"
    clang $ARM -fPIC -w -c -o "$TEMP/$1.o" "$TEMP/$1.c"
    ld.lld -shared -soname "$1" -o "$TEMP/$1" "$TEMP/$1.o"
}
clang $ARM $FLAGS -c -o "$TEMP/helper.o" "$HERE/helper.c"
stand_in libdl.so.2 "dlopen dlsym dlerror"
# Loaded from the start, because the Bluetooth library uses threads.
stand_in libpthread.so.0 "pthread_create"
stand_in libc.so.6 "__libc_start_main snprintf sscanf write read open close pipe poll memcpy memset memmove memchr
    memcmp strcmp strlen alarm time system getuid setuid setgid initgroups getpwnam execv signal _exit
    __aeabi_memcpy __aeabi_memcpy4 __aeabi_memcpy8 __aeabi_memset __aeabi_memset4 __aeabi_memset8
    __aeabi_memclr __aeabi_memclr4 __aeabi_memclr8 __aeabi_memmove"
ld.lld -dynamic-linker /lib/ld-linux-armhf.so.3 --hash-style=both --no-as-needed -s -o "$1" "$TEMP/helper.o" \
    "$TEMP/libdl.so.2" "$TEMP/libpthread.so.0" "$TEMP/libc.so.6"
