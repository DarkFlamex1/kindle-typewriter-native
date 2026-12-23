//! The e-ink framebuffer and the MediaTek "hwtcon" update calls.
//! Layouts follow FBInk's eink/mtk-kindle.h.

use std::ffi::CString;
use std::io;
use std::os::raw::{c_int, c_ulong};
use std::time::Duration;

pub const DU: u32 = 1;
pub const GC16: u32 = 2;
pub const A2: u32 = 6;

const FORCE_MONOCHROME: u32 = 0x02;
const TEMP_USE_AMBIENT: i32 = 0x1000;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Default)]
struct UpdateData {
    region: Rect,
    waveform: u32,
    mode: u32,
    marker: u32,
    temp: i32,
    flags: u32,
    dither_mode: i32,
    quant_bit: i32,
    alt_phys: u32,
    alt_width: u32,
    alt_height: u32,
    alt_region: Rect,
    swipe_direction: u32,
    swipe_steps: u32,
    hist_bw: u32,
    hist_gray: u32,
    ts_pxp: u32,
    ts_epdc: u32,
}

#[repr(C)]
struct FixInfo {
    id: [u8; 16],
    smem_start: c_ulong,
    smem_len: u32,
    kind: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    dir << 30 | (size as u32) << 16 | (b'F' as u32) << 8 | nr
}
const SEND_UPDATE: u32 = ioc(1, 0x2E, std::mem::size_of::<UpdateData>());
const WAIT_COMPLETE: u32 = ioc(3, 0x2F, 8);
const SET_PWRDOWN_DELAY: u32 = ioc(1, 0x30, 4);
const GET_PWRDOWN_DELAY: u32 = ioc(2, 0x31, 4);

fn ioctl<T>(fd: c_int, req: u32, arg: *mut T) -> io::Result<()> {
    if unsafe { libc::ioctl(fd, req as _, arg) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub struct Screen {
    fd: c_int,
    mem: *mut u8,
    len: usize,
    pub width: usize,
    pub height: usize,
    stride: usize,
    bytes: usize,
    marker: u32,
    old_delay: Option<i32>,
    simulated: bool,
}

/// Can be sent to the thread that waits for updates to finish.
#[derive(Clone, Copy)]
pub struct Waiter {
    fd: c_int,
    simulated: bool,
}

impl Waiter {
    pub fn wait(&self, marker: u32) -> io::Result<()> {
        if self.simulated {
            return Ok(());
        }
        let mut data = [marker, 0u32];
        ioctl(self.fd, WAIT_COMPLETE, data.as_mut_ptr())
    }
}

impl Screen {
    pub fn open(path: &str) -> io::Result<Screen> {
        let name = CString::new(path)?;
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut var = [0u32; 40];
        let mut fix: FixInfo = unsafe { std::mem::zeroed() };
        ioctl(fd, 0x4600, var.as_mut_ptr())?;
        ioctl(fd, 0x4602, &mut fix)?;
        let bytes = var[6] as usize / 8;
        if bytes != 1 && bytes != 4 {
            return Err(io::Error::new(io::ErrorKind::Other, format!("{} bits per pixel is not supported", var[6])));
        }
        let stride = fix.line_length as usize;
        let len = stride * var[1] as usize;
        let mem = unsafe {
            libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        if mem == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let mut screen = Screen {
            fd,
            mem: mem as *mut u8,
            len,
            width: var[0] as usize,
            height: var[1] as usize,
            stride,
            bytes,
            // Markers are shared by all programs, so start away from small ones.
            marker: 0x7470_0000,
            old_delay: None,
            simulated: false,
        };
        // Keep the panel powered between keystrokes. Waking it costs time.
        let mut delay = 0i32;
        if ioctl(fd, GET_PWRDOWN_DELAY, &mut delay).is_ok() {
            let mut wanted = 3000i32;
            if ioctl(fd, SET_PWRDOWN_DELAY, &mut wanted).is_ok() {
                screen.old_delay = Some(delay);
            }
        }
        println!(
            "screen {}x{} bpp={} stride={} rotate={} grayscale={} pwrdown_delay={}",
            screen.width, screen.height, var[6], stride, var[34], var[7], delay
        );
        Ok(screen)
    }

    /// Plain memory in place of a panel, for trying the program on a computer.
    pub fn simulated(width: usize, height: usize) -> Screen {
        let buf = vec![0u8; width * height].into_boxed_slice();
        Screen {
            fd: -1,
            mem: Box::leak(buf).as_mut_ptr(),
            len: width * height,
            width,
            height,
            stride: width,
            bytes: 1,
            marker: 0,
            old_delay: None,
            simulated: true,
        }
    }

    /// Like `simulated`, but in a file that another program can look at.
    pub fn fake(path: &str) -> io::Result<Screen> {
        let mut screen = Screen::simulated(1236, 1648);
        let name = CString::new(path)?;
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC, 0o600) };
        if fd < 0 || unsafe { libc::ftruncate(fd, screen.len as _) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        let mem = unsafe { libc::mmap(std::ptr::null_mut(), screen.len, prot, libc::MAP_SHARED, fd, 0) };
        if mem == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        screen.mem = mem as *mut u8;
        Ok(screen)
    }

    pub fn save_pgm(&mut self, path: &str) -> io::Result<()> {
        let mut out = format!("P5 {} {} 255\n", self.stride / self.bytes, self.height).into_bytes();
        let bytes = self.bytes;
        out.extend(self.pixels().iter().step_by(bytes));
        std::fs::write(path, out)
    }

    pub fn waiter(&self) -> Waiter {
        Waiter { fd: self.fd, simulated: self.simulated }
    }

    fn pixels(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.mem, self.len) }
    }

    pub fn full(&self) -> Rect {
        Rect { top: 0, left: 0, width: self.width as u32, height: self.height as u32 }
    }

    pub fn fill(&mut self, r: Rect, value: u8) {
        let (stride, bytes) = (self.stride, self.bytes);
        for y in r.top as usize..(r.top + r.height) as usize {
            let at = y * stride + r.left as usize * bytes;
            self.pixels()[at..at + r.width as usize * bytes].fill(value);
        }
    }

    /// Copy a region of an 8-bit gray page, as wide as the screen, to the
    /// framebuffer. Nothing shows until `update`.
    pub fn copy(&mut self, page: &[u8], r: Rect) {
        let (stride, bytes, width) = (self.stride, self.bytes, self.width);
        let (left, w) = (r.left as usize, r.width as usize);
        for y in r.top as usize..(r.top + r.height) as usize {
            let line = &page[y * width + left..][..w];
            let at = y * stride + left * bytes;
            let dst = &mut self.pixels()[at..at + w * bytes];
            if bytes == 1 {
                dst.copy_from_slice(line);
            } else {
                for (d, s) in dst.chunks_exact_mut(bytes).zip(line) {
                    d.fill(*s);
                }
            }
        }
    }

    /// Ask the panel to show a region and return at once.
    pub fn update(&mut self, region: Rect, waveform: u32, full: bool) -> io::Result<u32> {
        self.marker = self.marker.wrapping_add(1);
        if self.simulated {
            return Ok(self.marker);
        }
        let mut data = UpdateData {
            region,
            waveform,
            mode: full as u32,
            marker: self.marker,
            temp: TEMP_USE_AMBIENT,
            flags: if waveform == A2 { FORCE_MONOCHROME } else { 0 },
            hist_bw: DU,
            hist_gray: GC16,
            ..Default::default()
        };
        ioctl(self.fd, SEND_UPDATE, &mut data)?;
        Ok(self.marker)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        let all = self.full();
        self.fill(all, 255);
        let marker = self.update(all, GC16, true)?;
        let _ = self.waiter().wait(marker);
        std::thread::sleep(Duration::from_millis(20));
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if let Some(mut delay) = self.old_delay {
            let _ = ioctl(self.fd, SET_PWRDOWN_DELAY, &mut delay);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn update_layout_matches_the_driver() {
        assert_eq!(std::mem::size_of::<super::UpdateData>(), 96);
        assert_eq!(super::SEND_UPDATE, 0x4060_462E);
    }
}
