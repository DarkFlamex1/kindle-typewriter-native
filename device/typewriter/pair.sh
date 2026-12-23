#!/bin/sh
# Turns Bluetooth on and, until a keyboard has worked once, asks the Kindle's
# Bluetooth service to pair with the address in keyboard.txt. How it wants to be
# asked isn't documented, so this tries the likely ways and logs the answers.
KEYBOARD=$(cat keyboard.txt)
LOG=/var/log/messages
btfd() { echo "$(date +%T) btfd $1 = $2"; lipc-set-prop com.lab126.btfd "$1" "$2"; }

lipc-wait-event -m com.lab126.btfd '*' &
EVENTS=$!
START=$(wc -l <$LOG)
finish() {
    trap - EXIT TERM
    kill $EVENTS
    echo "== service log"
    tail -n "+$START" $LOG | grep -iE 'acebt|btfd|btmanagerd|bluetooth|hid' | tail -n 400
    echo "== addresses"
    # Only addresses and names. The file also has the pairing keys.
    grep -iE '^(\[|Address|Name|DevClass|Service)' /var/local/zbluetooth/bt_config.conf
    echo "== inputs"
    grep -E '^[NH]:' /proc/bus/input/devices
    sync
    exit 0
}
trap finish EXIT TERM

state() { lipc-get-prop com.lab126.btfd BTstate; }
is_on() {
    for i in 1 2 3 4 5 6 7 8; do
        case "$(state)" in '' | 0) sleep 1 ;; *) return 0 ;; esac
    done
    return 1
}

echo "$(date +%T) state $(state)"
btfd BTenable 1:1
if ! is_on; then
    echo "$(date +%T) still off, toggling airplane mode for Bluetooth"
    btfd BTflightMode 1
    sleep 2
    btfd BTflightMode 0
    sleep 1
    btfd BTenable 1:1
    is_on
fi
echo "$(date +%T) state $(state)"

# A paired keyboard calls the Kindle by itself, so only stay to log.
if [ -f paired ]; then
    for i in 1 2 3 4 5 6 7 8 9 10 11 12; do sleep 5; done
    exit 0
fi

UPPER=$(echo "$KEYBOARD" | tr a-f A-F)
LOWER=$(echo "$KEYBOARD" | tr A-F a-f)
for ADDRESS in "$UPPER" "$LOWER"; do
    for STEP in Bond Connect; do
        btfd $STEP "$ADDRESS"
        for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
            sleep 1
            if [ -f paired ]; then
                echo "$(date +%T) keyboard works after $STEP $ADDRESS"
                exit 0
            fi
        done
    done
done
echo "$(date +%T) nothing worked"
