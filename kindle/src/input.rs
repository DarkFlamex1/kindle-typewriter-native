//! Keyboards and the touchscreen, read straight from /dev/input.
//! Skipping X also means no udev rules on the Kindle's system partition.

use std::ffi::CString;
use std::os::raw::{c_int, c_ulong};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Event {
    sec: c_ulong,
    usec: c_ulong,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

impl Event {
    pub fn micros(&self) -> i64 {
        self.sec as i64 * 1_000_000 + self.usec as i64
    }
}

pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
pub const KEY_POWER: u16 = 116;
const ABS_MT_X: u16 = 0x35;
/// The finger's id, or -1 when it lifts. The Paperwhite 5 has no BTN_TOUCH.
pub const ABS_MT_TRACKING_ID: u16 = 0x39;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Keyboard,
    Touch,
    Power,
}

pub struct Device {
    pub fd: c_int,
    pub path: String,
    pub kind: Kind,
}

const fn ioc(dir: u32, nr: u32, size: u32) -> u32 {
    dir << 30 | size << 16 | (b'E' as u32) << 8 | nr
}

fn has(bits: &[u8], n: u16) -> bool {
    bits[n as usize / 8] >> (n % 8) & 1 == 1
}

impl Device {
    /// Open and grab the device if it is a keyboard or the touchscreen.
    pub fn open(path: &str) -> Option<Device> {
        let name = CString::new(path).ok()?;
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let (mut keys, mut abs) = ([0u8; 96], [0u8; 8]);
        unsafe {
            libc::ioctl(fd, ioc(2, 0x20 + EV_KEY as u32, 96) as _, keys.as_mut_ptr());
            libc::ioctl(fd, ioc(2, 0x20 + EV_ABS as u32, 8) as _, abs.as_mut_ptr());
        }
        // KEY_Q and KEY_SPACE: power buttons and page keys have neither.
        let kind = if has(&keys, 16) && has(&keys, 57) {
            Kind::Keyboard
        } else if has(&abs, ABS_MT_X) {
            Kind::Touch
        } else if has(&keys, KEY_POWER) {
            Kind::Power
        } else {
            unsafe { libc::close(fd) };
            return None;
        };
        unsafe {
            // Keep the Kindle's own interface from acting on this input too.
            // Not the power button: holding it must always restart the Kindle.
            if kind != Kind::Power {
                libc::ioctl(fd, ioc(1, 0x90, 4) as _, 1 as c_int);
            }
            let mut clock = libc::CLOCK_MONOTONIC;
            libc::ioctl(fd, ioc(1, 0xa0, 4) as _, &mut clock as *mut c_int);
        }
        Some(Device { fd, path: path.to_string(), kind })
    }

    /// For tests: a pipe that carries events, with its kind in its name.
    pub fn open_pipe(path: &str) -> Option<Device> {
        let kind = match path.rsplit('-').next()? {
            "keyboard" => Kind::Keyboard,
            "touch" => Kind::Touch,
            "power" => Kind::Power,
            _ => return None,
        };
        let name = CString::new(path).ok()?;
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) };
        (fd >= 0).then(|| Device { fd, path: path.to_string(), kind })
    }

    /// Everything waiting to be read. None when the device is gone.
    pub fn read(&self) -> Option<Vec<Event>> {
        let mut out = Vec::new();
        let size = std::mem::size_of::<Event>();
        loop {
            let mut buf = [Event { sec: 0, usec: 0, kind: 0, code: 0, value: 0 }; 64];
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut _, size * buf.len()) };
            if n < 0 {
                return match std::io::Error::last_os_error().raw_os_error() {
                    Some(libc::EAGAIN) | Some(libc::EINTR) => Some(out),
                    _ => None,
                };
            }
            if n == 0 {
                return None;
            }
            out.extend_from_slice(&buf[..n as usize / size]);
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

pub fn now_micros() -> i64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as i64 * 1_000_000 + t.tv_nsec as i64 / 1000
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Char(u8),
    Backspace,
    DeleteWord,
    Refresh,
    Quit,
}

#[derive(Default)]
pub struct Keymap {
    shift: u8,
    ctrl: u8,
    alt: u8,
    caps: bool,
}

impl Keymap {
    /// US layout. `value` is 1 for a press, 2 for a repeat, 0 for a release.
    pub fn key(&mut self, code: u16, value: i32) -> Option<Action> {
        let hold = |bits: &mut u8, bit: u8| {
            if value == 0 { *bits &= !bit } else { *bits |= bit }
        };
        match code {
            42 => { hold(&mut self.shift, 1); return None }
            54 => { hold(&mut self.shift, 2); return None }
            29 => { hold(&mut self.ctrl, 1); return None }
            97 => { hold(&mut self.ctrl, 2); return None }
            56 => { hold(&mut self.alt, 1); return None }
            100 => { hold(&mut self.alt, 2); return None }
            _ => {}
        }
        if value == 0 {
            return None;
        }
        if code == 58 {
            self.caps ^= value == 1;
            return None;
        }
        if self.ctrl != 0 {
            return match code {
                14 | 17 => Some(Action::DeleteWord),
                38 => Some(Action::Refresh),
                16 => Some(Action::Quit),
                _ => None,
            };
        }
        if self.alt != 0 {
            return None;
        }
        let shift = self.shift != 0;
        let plain: &[u8; 58] = b"\0\x001234567890-=\0\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
        let upper: &[u8; 58] = b"\0\0!@#$%^&*()_+\0\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
        let c = match code {
            14 => return Some(Action::Backspace),
            96 => b'\n',
            // Keypad, always as numbers
            71..=83 => b"789-456+1230."[code as usize - 71],
            98 => b'/',
            0..=57 => {
                let c = plain[code as usize];
                let up = if c.is_ascii_lowercase() { shift ^ self.caps } else { shift };
                if up { upper[code as usize] } else { c }
            }
            _ => 0,
        };
        (c != 0).then_some(Action::Char(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_shift_and_caps() {
        let mut k = Keymap::default();
        assert_eq!(k.key(30, 1), Some(Action::Char(b'a')));
        assert_eq!(k.key(30, 0), None);
        k.key(42, 1);
        assert_eq!(k.key(30, 1), Some(Action::Char(b'A')));
        assert_eq!(k.key(2, 1), Some(Action::Char(b'!')));
        k.key(58, 1);
        assert_eq!(k.key(30, 1), Some(Action::Char(b'a')));
        k.key(42, 0);
        assert_eq!(k.key(30, 1), Some(Action::Char(b'A')));
        assert_eq!(k.key(2, 1), Some(Action::Char(b'1')));
    }

    #[test]
    fn table_edges() {
        let mut k = Keymap::default();
        for (code, c) in [(16, b'q'), (28, b'\n'), (40, b'\''), (41, b'`'), (43, b'\\'), (44, b'z'), (53, b'/'), (57, b' '), (82, b'0'), (83, b'.')] {
            assert_eq!(k.key(code, 1), Some(Action::Char(c)), "code {code}");
        }
        k.key(29, 1);
        assert_eq!(k.key(16, 1), Some(Action::Quit));
    }
}
