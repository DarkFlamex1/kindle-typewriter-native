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

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
pub const KEY_POWER: u16 = 116;
const ABS_MT_SLOT: u16 = 0x2F;
const ABS_MT_X: u16 = 0x35;
const ABS_MT_Y: u16 = 0x36;
/// The finger's id, or -1 when it lifts. The Paperwhite 5 has no BTN_TOUCH.
const ABS_MT_TRACKING_ID: u16 = 0x39;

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
    /// What a keyboard calls itself
    pub name: String,
    /// Lowest and highest x and y of a touchscreen
    range: [(i32, i32); 2],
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
        let mut range = [(0, 0); 2];
        if kind == Kind::Touch {
            for (code, r) in [ABS_MT_X, ABS_MT_Y].into_iter().zip(&mut range) {
                // value, minimum, maximum, fuzz, flat, resolution
                let mut info = [0i32; 6];
                unsafe { libc::ioctl(fd, ioc(2, 0x40 + code as u32, 24) as _, info.as_mut_ptr()) };
                *r = (info[1], info[2]);
            }
            println!("touch range {range:?}");
        }
        let mut text = [0u8; 256];
        // The last byte stays 0.
        unsafe { libc::ioctl(fd, ioc(2, 0x06, 255) as _, text.as_mut_ptr()) };
        let name = String::from_utf8_lossy(text.split(|&c| c == 0).next().unwrap_or(&[])).trim().to_string();
        let name = if name.is_empty() { "Keyboard".to_string() } else { name };
        Some(Device { fd, path: path.to_string(), kind, name, range })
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
        (fd >= 0).then(|| Device { fd, path: path.to_string(), kind, name: "Test Keyboard".to_string(), range: [(0, 0); 2] })
    }

    /// A touch position in pixels.
    fn to_screen(&self, at: (i32, i32), size: (usize, usize)) -> (i32, i32) {
        let scale = |v: i32, (low, high): (i32, i32), size: usize| {
            if high > low { ((v - low) as i64 * size as i64 / (high - low + 1) as i64) as i32 } else { v }
        };
        (scale(at.0, self.range[0], size.0), scale(at.1, self.range[1], size.1))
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

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Gesture {
    Tap(i32, i32),
    /// The finger moved up, to see what comes next
    SwipeUp,
    SwipeDown,
}

/// Follows the first finger. Others are ignored.
#[derive(Default)]
pub struct Finger {
    slot: i32,
    /// The driver only reports what changed, so this outlives a touch.
    at: (i32, i32),
    down: bool,
    start: Option<(i32, i32)>,
}

impl Finger {
    pub fn event(&mut self, device: &Device, e: &Event, size: (usize, usize)) -> Option<Gesture> {
        match (e.kind, e.code) {
            (EV_ABS, ABS_MT_SLOT) => self.slot = e.value,
            (EV_ABS, _) if self.slot != 0 => {}
            (EV_ABS, ABS_MT_X) => self.at.0 = e.value,
            (EV_ABS, ABS_MT_Y) => self.at.1 = e.value,
            (EV_ABS, ABS_MT_TRACKING_ID) => self.down = e.value >= 0,
            // The end of one report: only now is the position complete.
            (EV_SYN, 0) => {
                let (x, y) = device.to_screen(self.at, size);
                match (self.start, self.down) {
                    (None, true) => self.start = Some((x, y)),
                    (Some(from), false) => {
                        self.start = None;
                        return gesture(from, (x, y));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }
}

fn gesture(from: (i32, i32), to: (i32, i32)) -> Option<Gesture> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.abs().max(dy.abs()) < 40 {
        return Some(Gesture::Tap(from.0, from.1));
    }
    if dy.abs() < 120 || dy.abs() < dx.abs() {
        return None;
    }
    Some(if dy < 0 { Gesture::SwipeUp } else { Gesture::SwipeDown })
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Action {
    Char(char),
    Backspace,
    DeleteWord,
    Delete,
    Tab,
    Untab,
    Toggle,
    /// By a word instead of a letter if true
    Left(bool),
    Right(bool),
    Up,
    Down,
    /// The whole text instead of the line if true
    Home(bool),
    End(bool),
    PageUp,
    PageDown,
    Escape,
    New,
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
        let ctrl = self.ctrl != 0;
        let moved = match code {
            1 => Some(Action::Escape),
            102 => Some(Action::Home(ctrl)),
            103 => Some(Action::Up),
            104 => Some(Action::PageUp),
            105 => Some(Action::Left(ctrl)),
            106 => Some(Action::Right(ctrl)),
            107 => Some(Action::End(ctrl)),
            108 => Some(Action::Down),
            109 => Some(Action::PageDown),
            111 => Some(Action::Delete),
            _ => None,
        };
        if moved.is_some() {
            return moved;
        }
        if ctrl {
            return match code {
                14 | 17 => Some(Action::DeleteWord),
                28 | 96 => Some(Action::Toggle),
                49 => Some(Action::New),
                38 => Some(Action::Refresh),
                16 => Some(Action::Quit),
                _ => None,
            };
        }
        if self.alt != 0 {
            return None;
        }
        let shift = self.shift != 0;
        let plain: &[u8; 58] = b"\0\x001234567890-=\0\0qwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
        let upper: &[u8; 58] = b"\0\0!@#$%^&*()_+\0\0QWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
        let c = match code {
            14 => return Some(Action::Backspace),
            15 => return Some(if shift { Action::Untab } else { Action::Tab }),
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
        (c != 0).then_some(Action::Char(c as char))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_shift_and_caps() {
        let mut k = Keymap::default();
        assert_eq!(k.key(30, 1), Some(Action::Char('a')));
        assert_eq!(k.key(30, 0), None);
        k.key(42, 1);
        assert_eq!(k.key(30, 1), Some(Action::Char('A')));
        assert_eq!(k.key(2, 1), Some(Action::Char('!')));
        k.key(58, 1);
        assert_eq!(k.key(30, 1), Some(Action::Char('a')));
        k.key(42, 0);
        assert_eq!(k.key(30, 1), Some(Action::Char('A')));
        assert_eq!(k.key(2, 1), Some(Action::Char('1')));
    }

    #[test]
    fn table_edges() {
        let mut k = Keymap::default();
        for (code, c) in [(16, 'q'), (28, '\n'), (40, '\''), (41, '`'), (43, '\\'), (44, 'z'), (53, '/'), (57, ' '), (82, '0'), (83, '.')] {
            assert_eq!(k.key(code, 1), Some(Action::Char(c)), "code {code}");
        }
        k.key(29, 1);
        assert_eq!(k.key(16, 1), Some(Action::Quit));
    }

    #[test]
    fn moving_and_ctrl() {
        let mut k = Keymap::default();
        assert_eq!(k.key(105, 1), Some(Action::Left(false)));
        assert_eq!(k.key(15, 1), Some(Action::Tab));
        k.key(97, 1);
        assert_eq!(k.key(105, 2), Some(Action::Left(true)));
        assert_eq!(k.key(28, 1), Some(Action::Toggle));
    }

    #[test]
    fn gestures() {
        assert_eq!(gesture((100, 100), (110, 95)), Some(Gesture::Tap(100, 100)));
        assert_eq!(gesture((100, 900), (150, 300)), Some(Gesture::SwipeUp));
        assert_eq!(gesture((100, 300), (150, 900)), Some(Gesture::SwipeDown));
        assert_eq!(gesture((100, 300), (900, 400)), None);
    }

    #[test]
    fn touch_positions_fit_the_screen() {
        let mut d = Device { fd: -1, path: String::new(), kind: Kind::Touch, name: String::new(), range: [(0, 4095), (0, 4095)] };
        assert_eq!(d.to_screen((2048, 4095), (1000, 2000)), (500, 1999));
        d.range = [(0, 0); 2];
        assert_eq!(d.to_screen((7, 8), (1000, 2000)), (7, 8));
    }
}
