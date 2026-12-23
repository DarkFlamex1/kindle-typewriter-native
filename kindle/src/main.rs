//! A typewriter for MediaTek Kindles (Paperwhite 5 and later).
//!
//!   typewriter [--waveform a2|du] [--message TEXT] [--paired-file PATH]
//!   typewriter --bench            measure the panel, no keyboard needed
//!   typewriter --simulate OUT.pgm < text

mod doc;
mod input;
mod screen;

use doc::{changed_runs, Doc, BLANK};
use input::{now_micros, Action, Device, Keymap, Kind};
use screen::{Rect, Screen, A2, DU, GC16};
use std::collections::HashSet;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const CELL_W: usize = 24;
const CELL_H: usize = 48;
const LINE_H: usize = 52;
const MARGIN: usize = 60;
const CARET_H: usize = 4;
/// The caret appears when typing pauses. Drawn on every key, it would still be
/// changing the pixels the next letter needs, and that letter would have to wait.
const CARET_DELAY_MS: i32 = 600;
static FONT: &[u8] = include_bytes!("font.bin");
static STOP: AtomicBool = AtomicBool::new(false);
/// When the program last made progress, for the watchdog.
static ALIVE: AtomicI32 = AtomicI32::new(0);
const STUCK_SECONDS: i32 = 15;
const NO_KEYBOARD_SECONDS: i64 = 180;
const HOLD_TO_CLOSE_MICROS: i64 = 1_000_000;

fn alive() {
    ALIVE.store((now_micros() / 1_000_000) as i32, Ordering::Relaxed);
}

/// End the program if it hangs, so the launch script can bring back the
/// Kindle's own interface.
fn start_watchdog() {
    alive();
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        if (now_micros() / 1_000_000) as i32 - ALIVE.load(Ordering::Relaxed) > STUCK_SECONDS {
            println!("stuck for {STUCK_SECONDS} seconds, giving up");
            unsafe { libc::_exit(3) };
        }
    });
}

struct Paper {
    screen: Screen,
    waveform: u32,
    cols: usize,
    left: usize,
    shown: Vec<u8>,
    caret: Option<(usize, usize)>,
}

impl Paper {
    fn new(screen: Screen, waveform: u32) -> Paper {
        let cols = (screen.width - 2 * MARGIN) / CELL_W;
        let rows = (screen.height - 2 * MARGIN) / LINE_H;
        let left = (screen.width - cols * CELL_W) / 2;
        Paper { screen, waveform, cols, left, shown: vec![BLANK; cols * rows], caret: None }
    }

    fn rows(&self) -> usize {
        self.shown.len() / self.cols
    }

    fn draw_run(&mut self, cells: &[u8], (row, from, to): (usize, usize, usize)) -> Rect {
        for col in from..to {
            let glyph = (cells[row * self.cols + col].clamp(0x20, 0x7E) - 0x20) as usize * CELL_W * CELL_H;
            let (x, y) = (self.left + col * CELL_W, MARGIN + row * LINE_H);
            self.screen.blit(x, y, CELL_W, &FONT[glyph..glyph + CELL_W * CELL_H]);
        }
        Rect {
            top: (MARGIN + row * LINE_H) as u32,
            left: (self.left + from * CELL_W) as u32,
            width: ((to - from) * CELL_W) as u32,
            height: CELL_H as u32,
        }
    }

    /// Bring the panel in line with `cells`. Returns the markers of the updates.
    fn show(&mut self, cells: Vec<u8>, flash: bool) -> io::Result<Vec<u32>> {
        let mut markers = Vec::new();
        if flash {
            self.caret = None;
            let all = self.screen.full();
            self.screen.fill(all, 255);
            for row in 0..self.rows() {
                self.draw_run(&cells, (row, 0, self.cols));
            }
            markers.push(self.screen.update(all, GC16, true)?);
        } else {
            for run in changed_runs(&self.shown, &cells, self.cols) {
                let rect = self.draw_run(&cells, run);
                markers.push(self.screen.update(rect, self.waveform, false)?);
            }
        }
        self.shown = cells;
        Ok(markers)
    }

    /// The caret sits in the gap below the letters, so it never shares pixels
    /// with them and hiding it can't hold up a letter.
    fn set_caret(&mut self, at: Option<(usize, usize)>) -> io::Result<()> {
        if self.caret == at {
            return Ok(());
        }
        for (pos, value) in [(self.caret, 255), (at, 0)] {
            if let Some((col, row)) = pos {
                let rect = Rect {
                    top: (MARGIN + row * LINE_H + CELL_H) as u32,
                    left: (self.left + col * CELL_W) as u32,
                    width: CELL_W as u32,
                    height: CARET_H as u32,
                };
                self.screen.fill(rect, value);
                self.screen.update(rect, self.waveform, false)?;
            }
        }
        self.caret = at;
        Ok(())
    }

    /// One line in the bottom margin, clear of the text. Empty removes it.
    fn status(&mut self, text: &str) -> io::Result<()> {
        let rect = Rect {
            top: (self.screen.height - CELL_H - 8) as u32,
            left: self.left as u32,
            width: (self.cols * CELL_W) as u32,
            height: CELL_H as u32,
        };
        self.screen.fill(rect, 255);
        for (i, c) in text.bytes().take(self.cols).enumerate() {
            let glyph = (c.clamp(0x20, 0x7E) - 0x20) as usize * CELL_W * CELL_H;
            let x = self.left + i * CELL_W;
            self.screen.blit(x, rect.top as usize, CELL_W, &FONT[glyph..glyph + CELL_W * CELL_H]);
        }
        self.screen.update(rect, DU, false)?;
        Ok(())
    }

    fn message(&mut self, text: &str) -> io::Result<()> {
        let mut doc = Doc::new(self.cols, self.rows());
        text.bytes().for_each(|c| doc.insert(c));
        self.show(doc.view().cells, true)?;
        Ok(())
    }
}

/// Time from a key event to the update call, and to the finished pixels.
type Samples = Arc<Mutex<Vec<(i64, i64)>>>;

fn summary(name: &str, v: Vec<i64>) {
    println!("{}", describe(name, v));
}

fn describe(name: &str, mut v: Vec<i64>) -> String {
    if v.is_empty() {
        return format!("{name}: no samples");
    }
    v.sort();
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize] as f64 / 1000.0;
    format!("{name}: n={} median={:.1}ms p95={:.1}ms max={:.1}ms", v.len(), at(0.5), at(0.95), at(1.0))
}

/// Written at every pause in typing, so unplugged or crashed runs count too.
fn save_latency(samples: &[(i64, i64)]) {
    let text = format!(
        "{}\n{}\n",
        describe("key to update call", samples.iter().map(|s| s.0).collect()),
        describe("key to finished pixels", samples.iter().map(|s| s.1).collect())
    );
    let _ = std::fs::write("latency.txt", text);
}

fn scan(test_input: Option<&str>, devices: &mut Vec<Device>) {
    let mut names: Vec<String> = std::fs::read_dir(test_input.unwrap_or("/dev/input"))
        .map(|d| d.flatten().map(|e| e.path().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.retain(|n| n.contains("/event") && !devices.iter().any(|d| &d.path == n));
    for name in names {
        let device = if test_input.is_some() { Device::open_pipe(&name) } else { Device::open(&name) };
        if let Some(d) = device {
            println!("using {} as {:?}", d.path, d.kind);
            devices.push(d);
        }
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn run(mut paper: Paper, message: &str, paired_file: Option<String>, test_input: Option<&str>) -> io::Result<()> {
    let samples: Samples = Default::default();
    let (tx, rx) = mpsc::channel::<(u32, i64, i64)>();
    let (waiter, sink) = (paper.screen.waiter(), samples.clone());
    std::thread::spawn(move || {
        for (marker, pressed, sent) in rx {
            if waiter.wait(marker).is_ok() {
                sink.lock().unwrap().push((sent - pressed, now_micros() - pressed));
            }
        }
    });
    unsafe {
        // The waiter thread is already running, so only the typing loop gets
        // real-time priority.
        let param: libc::sched_param = {
            let mut p: libc::sched_param = std::mem::zeroed();
            p.sched_priority = 20;
            p
        };
        // Raw calls, because musl's wrappers always fail. 0 means this thread.
        libc::syscall(libc::SYS_sched_setscheduler, 0, libc::SCHED_FIFO, &param.sched_priority as *const i32);
        let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }

    let mut doc = Doc::new(paper.cols, paper.rows());
    let mut keymap = Keymap::default();
    let mut devices = Vec::new();
    scan(test_input, &mut devices);
    let mut finger_down: Option<i64> = None;
    let opened = now_micros();
    let (mut started, mut connected) = (false, false);
    let mut scanned = now_micros();
    let mut saved = 0;
    paper.message(message)?;
    println!("waiting for a keyboard");

    while !STOP.load(Ordering::Relaxed) {
        alive();
        let has_keyboard = devices.iter().any(|d| d.kind == Kind::Keyboard);
        if started && has_keyboard != connected {
            // Without this the page just looks frozen.
            paper.status(if has_keyboard { "" } else { "Keyboard disconnected. Tap to close." })?;
        }
        connected = has_keyboard;
        if finger_down.is_some_and(|t| now_micros() - t >= HOLD_TO_CLOSE_MICROS) {
            println!("closed by holding");
            break;
        }
        if has_keyboard && !started {
            started = true;
            println!("keyboard found after {:.1}s", (now_micros() - opened) as f64 / 1e6);
            if let Some(path) = &paired_file {
                let _ = std::fs::write(path, "");
            }
            paper.show(doc.view().cells, true)?;
        }
        if !started && now_micros() - opened > NO_KEYBOARD_SECONDS * 1_000_000 {
            println!("no keyboard came");
            break;
        }
        let mut fds: Vec<libc::pollfd> =
            devices.iter().map(|d| libc::pollfd { fd: d.fd, events: libc::POLLIN, revents: 0 }).collect();
        let caret_due = started && paper.caret.is_none();
        let timeout = match (finger_down, caret_due) {
            (Some(_), _) => 100,
            (None, true) => CARET_DELAY_MS,
            (None, false) => 1000,
        };
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
        if ready == 0 && caret_due && finger_down.is_none() {
            let cursor = doc.view().cursor;
            paper.set_caret(Some(cursor))?;
        } else if ready == 0 {
            let samples = samples.lock().unwrap();
            if samples.len() > saved {
                saved = samples.len();
                save_latency(&samples);
            }
        }
        // A keyboard that dropped out comes back under a new or reused name.
        if ready <= 0 || now_micros() - scanned > 5_000_000 {
            scanned = now_micros();
            scan(test_input, &mut devices);
        }
        if ready <= 0 {
            continue;
        }

        let mut first: Option<i64> = None;
        let mut refresh = false;
        let mut gone = HashSet::new();
        for (d, _) in devices.iter().zip(&fds).filter(|(_, f)| f.revents != 0) {
            let Some(events) = d.read() else {
                gone.insert(d.path.clone());
                continue;
            };
            for e in events {
                match (d.kind, e.kind) {
                    (Kind::Keyboard, input::EV_KEY) => match keymap.key(e.code, e.value) {
                        Some(Action::Quit) => STOP.store(true, Ordering::Relaxed),
                        Some(Action::Refresh) => refresh = true,
                        Some(action) => {
                            first.get_or_insert(e.micros());
                            match action {
                                Action::Char(b'\t') => (0..4).for_each(|_| doc.insert(b' ')),
                                Action::Char(c) => doc.insert(c),
                                Action::Backspace => doc.backspace(),
                                _ => doc.delete_word(),
                            }
                        }
                        None => {}
                    },
                    (Kind::Touch, input::EV_ABS) if e.code == input::ABS_MT_TRACKING_ID => {
                        println!("finger {}", if e.value >= 0 { "down" } else { "up" });
                        finger_down = (e.value >= 0).then_some(e.micros());
                        // With a keyboard, a stray tap must not lose the text.
                        if e.value >= 0 && !connected {
                            println!("closed by a tap");
                            STOP.store(true, Ordering::Relaxed);
                        }
                    }
                    (Kind::Power, input::EV_KEY) if e.code == input::KEY_POWER && e.value == 1 => {
                        println!("closed by the power button");
                        STOP.store(true, Ordering::Relaxed);
                    }
                    _ => {}
                }
            }
        }
        if !gone.is_empty() {
            println!("lost {gone:?}");
            devices.retain(|d| !gone.contains(&d.path));
            // A key held at that moment never gets its release.
            keymap = Keymap::default();
        }
        if refresh {
            paper.show(doc.view().cells, true)?;
        } else if let Some(pressed) = first {
            let view = doc.view();
            let markers = paper.show(view.cells, view.turned)?;
            let sent = now_micros();
            paper.set_caret(None)?;
            if let Some(&marker) = markers.last() {
                let _ = tx.send((marker, pressed, sent));
            }
        }
    }

    save_latency(&samples.lock().unwrap());
    paper.screen.clear()
}

fn bench(mut paper: Paper) -> io::Result<()> {
    let text: Vec<u8> = b"the quick brown fox jumps over the lazy dog. ".repeat(3)[..paper.cols * 2].to_vec();
    let waiter = paper.screen.waiter();
    let blank = vec![BLANK; paper.shown.len()];
    paper.message("Measuring the screen.\n\nThis takes under a minute. It goes back to the home screen by itself.")?;
    std::thread::sleep(Duration::from_secs(2));
    let mut failed = 0;
    for (name, waveform) in [("A2", A2), ("DU", DU)] {
        println!("measuring {name}");
        paper.waveform = waveform;
        paper.show(blank.clone(), true)?;
        std::thread::sleep(Duration::from_secs(1));

        let mut cells = blank.clone();
        let (mut call, mut done) = (Vec::new(), Vec::new());
        for (i, &c) in text.iter().enumerate() {
            cells[i] = c;
            let start = now_micros();
            let markers = paper.show(cells.clone(), false)?;
            call.push(now_micros() - start);
            if let Some(&m) = markers.last() {
                match waiter.wait(m) {
                    Ok(()) => done.push(now_micros() - start),
                    Err(e) => {
                        failed += 1;
                        println!("waiting for update {m:#x} failed: {e}");
                        if failed > 3 {
                            return Err(e);
                        }
                    }
                }
            }
            alive();
        }
        summary(&format!("{name} one at a time, update call"), call);
        summary(&format!("{name} one at a time, finished"), done);

        // Typing at 20 keys a second: does each letter still take as long
        // when earlier ones are still being drawn?
        let (tx, rx) = mpsc::channel::<(u32, i64)>();
        let reader = std::thread::spawn(move || {
            rx.iter().filter_map(|(m, t)| waiter.wait(m).ok().map(|_| now_micros() - t)).collect::<Vec<_>>()
        });
        for (i, &c) in text.iter().enumerate() {
            cells[3 * paper.cols + i] = c;
            let start = now_micros();
            if let Some(&m) = paper.show(cells.clone(), false)?.last() {
                let _ = tx.send((m, start));
            }
            alive();
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(tx);
        summary(&format!("{name} at 20 keys/s, finished"), reader.join().unwrap());
        std::thread::sleep(Duration::from_secs(2));
    }
    paper.screen.clear()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut waveform, mut message) = (A2, "Waiting for a keyboard.".to_string());
    let (mut paired_file, mut simulate, mut benchmark) = (None, None, false);
    let (mut test_input, mut fake_screen) = (None, None);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(io::Error::new(io::ErrorKind::InvalidInput, format!("{arg} needs a value")));
        match arg.as_str() {
            "--waveform" => waveform = if value()? == "du" { DU } else { A2 },
            "--message" => message = value()?.replace("\\n", "\n"),
            "--paired-file" => paired_file = Some(value()?),
            "--simulate" => simulate = Some(value()?),
            // For tests: read events from pipes in this folder, and draw to a file.
            "--test-input" => test_input = Some(value()?),
            "--fake-screen" => fake_screen = Some(value()?),
            "--bench" => benchmark = true,
            _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown option {arg}"))),
        }
    }
    if let Some(out) = simulate {
        let mut paper = Paper::new(Screen::simulated(1236, 1648), waveform);
        paper.screen.clear()?;
        let mut doc = Doc::new(paper.cols, paper.rows());
        let mut text = Vec::new();
        io::stdin().read_to_end(&mut text)?;
        for c in text {
            doc.insert(c);
            let view = doc.view();
            paper.show(view.cells, view.turned)?;
        }
        let cursor = doc.view().cursor;
        paper.set_caret(Some(cursor))?;
        return paper.screen.save_pgm(&out);
    }
    start_watchdog();
    let screen = match fake_screen {
        Some(file) => Screen::fake(&file)?,
        None => Screen::open("/dev/fb0")?,
    };
    let paper = Paper::new(screen, waveform);
    if benchmark { bench(paper) } else { run(paper, &message, paired_file, test_input.as_deref()) }
}
