# Kindle typewriter

Type on a jailbroken Kindle with a Bluetooth keyboard, as fast as the screen allows. Text is not saved. There is also a Linux app that turns a laptop into that keyboard.

Written for the Paperwhite 5 on firmware 5.19.2. Pairing and typing work there. If the keyboard doesn't connect, turn on Bluetooth in the Kindle's settings: whether `pair.sh` can do that by itself is not confirmed yet.

## Use

1. Connect the Kindle over USB, mount it, and run `./install`.
2. Unplug it and open **Typewriter check** in the library. It measures the screen and writes `typewriter/check.txt`.
3. Run `laptop/kindle-keyboard`. It asks for your password, because Bluetooth restarts in keyboard mode. Closing the window restores it.
4. Open **Typewriter** on the Kindle. The first time, accept the pairing on the laptop.

| On the Kindle | |
|---|---|
| Ctrl+Q, the power button, or a finger held for a second | Close |
| Tap, while no keyboard is connected | Close |
| Ctrl+L | Redraw the page to remove ghosting |
| Ctrl+Backspace, Ctrl+W | Delete a word |

US layout and ASCII only.

## How it works

- `kindle/` is a static Rust program. It reads `/dev/input` and writes `/dev/fb0` itself, without X.
- Only changed cells are redrawn, with the panel's black-and-white A2 mode. `--waveform du` is slower with less ghosting.
- The caret waits for a pause in typing and has its own pixels, so it never delays a letter.
- The Kindle's own Bluetooth service handles the keyboard. `device/typewriter/run.sh` only lets it open `/dev/uhid`, until the next reboot. Nothing is written to the system partition.
- `laptop/bluetooth-keyboard-mode` is the only part that runs as root. Its settings are in `/run`.

Logs are in `typewriter/` on the Kindle: `latency.txt` (key-to-pixel times), `run.log`, `pair.log` and `check.txt`.

## Tests

```bash
python3 -m unittest tests/test_hid.py
```

```bash
cd kindle && cargo test
```

`tests/test_app.py` runs the Kindle app on this computer. It gets its events from pipes, so no input device is made. Build with `cargo build --release` first.

## Credits

The built-in font is drawn from DejaVu Sans Mono ([license](kindle/FONT-LICENSE)). The screen update calls follow [FBInk](https://github.com/NiLuJe/FBInk).
