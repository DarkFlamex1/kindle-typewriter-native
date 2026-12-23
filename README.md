# Kindle typewriter

Type on a jailbroken Kindle with a Bluetooth keyboard, as fast as the screen allows. Notes are plain Markdown files, shown formatted while you write, and can be sorted into vaults with their own passwords. There is also a Linux app that turns a laptop into that keyboard.

Written for the Paperwhite 5 on firmware 5.19.2. It works there. If the keyboard doesn't connect, turn on Bluetooth in the Kindle's settings: whether `pair.sh` can do that by itself is not confirmed yet.

## Use

1. Connect the Kindle over USB and run `./install`. It mounts the Kindle if needed, and unmounts it again.
2. Unplug it. Run `laptop/kindle-keyboard`. It asks for your password, because Bluetooth restarts in keyboard mode. Closing the window restores it.
3. Open **Typewriter** on the Kindle. The first time, accept the pairing on the laptop.

`./install` needs `rustup`, `clang` and `lld`.

## Vaults

The typewriter starts on a list of vaults. A vault is a folder of notes, so that people who share a Kindle can keep theirs apart. **Notes** holds the notes that are in no vault. Tap **+** to make a vault: type its name, then a password, or just Enter for none.

A vault marked "Locked" asks for its password. After that it stays open until the typewriter closes, with ×, Ctrl+Q or the power button. The next time it asks again, so close it before you hand over the Kindle.

A password only hides a vault inside the typewriter. The notes are not encrypted, and anyone who plugs the Kindle into a computer can read all of them. Don't use a password that matters elsewhere. If you forget one, delete `.password` in the vault's folder on a computer, and the vault opens without it.

## Other keyboards

Tap the footer, in the notes or in a note, to see the keyboards nearby. Put yours in pairing mode and tap it. If it needs a code, the Kindle shows it. The list closes by itself once the keyboard connects, or with ×, Esc or a tap above it. The Kindle only searches while the list is open. After about two minutes it waits for a tap on the last line.

The keyboard you are using is at the top, marked "Connected". One marked "Paired" connects by itself when you switch it on. If it doesn't, tap it twice to forget the old pairing and pair again. You may have to forget the Kindle on the keyboard's side too.

This is new: codes and Bluetooth Low Energy keyboards have only been tested with a stand-in for the Kindle's Bluetooth service.

| Touch | |
|---|---|
| Top of the page | Open the bar: back to the notes, refresh the screen, close (×) |
| The title | Rename the note |
| A checkbox | Check it off, or back on |
| Text | Put the cursor there |
| Swipe up or down | Next or previous page. The cursor stays where it was |

| Keys | |
|---|---|
| Esc | Back: from a note to the notes, from there to the vaults |
| Ctrl+N | New note, or a new vault from the list of vaults |
| Ctrl+Enter | Check off the task under the cursor |
| Tab, Shift+Tab | Move a list item in or out |
| Ctrl+Backspace, Ctrl+W | Delete a word |
| Ctrl+L | Refresh the screen to remove ghosting |
| Ctrl+Q, or the power button | Close |

Arrows, Home, End, Page Up and Page Down work, with Ctrl too. The keyboard is US layout and ASCII only. Files can hold any UTF-8 text; characters the font lacks show as a box and are saved unchanged.

Shown formatted: `#` headings, `-` lists, `- [ ]` tasks, `1.` lists, `>` quotes, `---`, code, `**bold**`, `*italic*` and `~~strike~~`. Enter continues a list, and Enter on an empty item ends it. The marks inside a line show while the cursor is on it.

## Your files

Notes are in `writing/` on the Kindle's USB drive, one `.md` file each, and each vault is a folder in there. Close the typewriter before you plug in the cable. Folders inside a vault are not listed.

The title at the top of a note is its file name, and isn't part of the text. A new note opens with the title ready to type, and Enter goes on to the text. Without a title it is called after the date. Names have letters, numbers, `-` and `_`. A space becomes `-`, and other characters are ignored. A name that is taken gets a number. The file is renamed when you leave the title. A new note left without a title or text is removed.

A note is saved a second after you stop typing, and every five seconds while you type. Each save first goes to a buffer in `typewriter/buffers/`, in a folder of its own for each vault, then to the note. Both are written in full as a new file before they replace the old one. After a crash or an empty battery, the next start puts back what the note is missing. If the note was also changed elsewhere, both versions are kept, one as `name-recovered.md`.

## How it works

- `kindle/` is a static Rust program. It reads `/dev/input` and writes `/dev/fb0` itself, without X.
- Only changed pixels are redrawn, with the panel's black-and-white A2 mode. `--waveform du` is slower with less ghosting.
- The caret waits for a pause in typing, the word count is drawn after the letter, and saving has its own thread, so none of them delay a letter.
- The Kindle's own Bluetooth service handles the keyboard. `device/typewriter/run.sh` only lets it open `/dev/uhid`, until the next reboot. Nothing is written to the system partition.
- The list of keyboards comes from `kindle/bluetooth/helper.c`, a separate program that uses the Kindle's own `libace_bt.so`. It ends when the list closes. The Kindle's own lists only show audio devices.
- `laptop/bluetooth-keyboard-mode` is the only part that runs as root. Its settings are in `/run`.

Logs are in `typewriter/` on the Kindle: `latency.txt` (key-to-pixel times), `run.log`, `pair.log` and `find.log` (the list of keyboards).

## Tests

```bash
python3 -m unittest tests/test_hid.py
```

```bash
cd kindle && cargo test
```

```bash
cd tests && python3 -m unittest test_app test_bluetooth
```

The last ones run the Kindle app on this computer. It gets its events from pipes, so no input device is made, and `tests/fake_ace_bt.c` stands in for the Bluetooth library. Build with `cargo build --release` first.

## Credits

The built-in fonts are drawn from Noto ([license](kindle/FONT-LICENSE-NOTO)), with a few characters from DejaVu Sans ([license](kindle/FONT-LICENSE)). The screen update calls follow [FBInk](https://github.com/NiLuJe/FBInk).
