//! A typewriter for MediaTek Kindles (Paperwhite 5 and later).
//!
//!   typewriter [--waveform a2|du] [--notes DIR] [--buffers DIR]
//!              [--pair-command COMMAND] [--paired-file PATH]
//!   typewriter --bench            measure the panel, no keyboard needed
//!   typewriter --simulate OUT.pgm < text

mod app;
mod canvas;
mod doc;
mod editor;
mod font;
mod input;
mod markdown;
mod screen;
mod store;

use app::{App, Change};
use canvas::{Canvas, Row};
use editor::Editor;
use font::Face;
use input::{now_micros, Device, Finger, Keymap, Kind};
use screen::{Screen, A2, DU};
use std::collections::HashSet;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// The caret appears when typing pauses. Drawn on every key, it would take
/// panel time from the letters.
const PAUSE_MICROS: i64 = 600_000;
static STOP: AtomicBool = AtomicBool::new(false);
/// When the program last made progress, for the watchdog.
static ALIVE: AtomicI32 = AtomicI32::new(0);
const STUCK_SECONDS: i32 = 15;
/// The Kindle doesn't sleep while this runs, so don't stay open for nobody.
const IDLE_MICROS: i64 = 600_000_000;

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

/// The name of a note without a name.
fn today() -> String {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        format!("{}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday)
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

fn run(mut canvas: Canvas, mut app: App, paired_file: Option<String>, test_input: Option<&str>) -> io::Result<()> {
    let samples: Samples = Default::default();
    let (tx, rx) = mpsc::channel::<(u32, i64, i64)>();
    let (waiter, sink) = (canvas.screen.waiter(), samples.clone());
    std::thread::spawn(move || {
        for (marker, pressed, sent) in rx {
            if waiter.wait(marker).is_ok() {
                sink.lock().unwrap().push((sent - pressed, now_micros() - pressed));
            }
        }
    });
    unsafe {
        // The waiting and saving threads are already running, so only the
        // typing loop gets real-time priority. RESET_ON_FORK keeps it from the
        // pairing script too.
        const RESET_ON_FORK: libc::c_int = 0x4000_0000;
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = 20;
        // Raw calls, because musl's wrappers always fail. 0 means this thread.
        let policy = libc::SCHED_FIFO | RESET_ON_FORK;
        libc::syscall(libc::SYS_sched_setscheduler, 0, policy, &param.sched_priority as *const i32);
        let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }

    let size = (canvas.screen.width, canvas.screen.height);
    let mut keymap = Keymap::default();
    let mut finger = Finger::default();
    let mut devices = Vec::new();
    scan(test_input, &mut devices);
    let mut scanned = now_micros();
    let (mut last_typed, mut last_input) = (0, now_micros());
    let mut measured = 0;
    canvas.flash(app.rows())?;
    println!("ready");

    while !STOP.load(Ordering::Relaxed) && !app.closed {
        alive();
        let now = now_micros();
        let has_keyboard = devices.iter().any(|d| d.kind == Kind::Keyboard);
        let mut change = app.set_keyboard(has_keyboard);
        if change != Change::None {
            last_input = now;
            println!("keyboard {}", if has_keyboard { "connected" } else { "disconnected" });
            if let (true, Some(path)) = (has_keyboard, &paired_file) {
                let _ = std::fs::write(path, "");
            }
        }
        if !app.has_keyboard() && now - last_input > IDLE_MICROS {
            println!("closed because nobody is here");
            break;
        }
        let paused = now - last_typed >= PAUSE_MICROS;
        let ticked = app.tick(now, paused);
        change = if ticked > change { ticked } else { change };
        if change != Change::None {
            canvas.show(app.rows(), DU)?;
        }
        if paused && !canvas.has_caret() {
            canvas.set_caret(app.caret())?;
        }

        let timeout = if !paused {
            ((last_typed + PAUSE_MICROS - now) / 1000 + 1) as i32
        } else if app.unsaved() {
            250
        } else {
            1000
        };
        let mut fds: Vec<libc::pollfd> =
            devices.iter().map(|d| libc::pollfd { fd: d.fd, events: libc::POLLIN, revents: 0 }).collect();
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
        if ready == 0 {
            let samples = samples.lock().unwrap();
            if samples.len() > measured {
                measured = samples.len();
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
        let mut change = Change::None;
        let mut gone = HashSet::new();
        for (d, _) in devices.iter().zip(&fds).filter(|(_, f)| f.revents != 0) {
            let Some(events) = d.read() else {
                gone.insert(d.path.clone());
                continue;
            };
            for e in events {
                let new = match (d.kind, e.kind) {
                    (Kind::Keyboard, input::EV_KEY) => keymap.key(e.code, e.value).map(|action| {
                        first.get_or_insert(e.micros());
                        app.key(action, now_micros())
                    }),
                    (Kind::Touch, _) => finger.event(d, &e, size).map(|gesture| {
                        println!("{gesture:?}");
                        app.gesture(gesture, now_micros())
                    }),
                    (Kind::Power, input::EV_KEY) if e.code == input::KEY_POWER && e.value == 1 => {
                        println!("closed by the power button");
                        STOP.store(true, Ordering::Relaxed);
                        None
                    }
                    _ => None,
                };
                change = new.filter(|n| *n > change).unwrap_or(change);
                last_input = now_micros();
            }
        }
        if !gone.is_empty() {
            println!("lost {gone:?}");
            devices.retain(|d| !gone.contains(&d.path));
            // A key held at that moment never gets its release.
            keymap = Keymap::default();
        }
        if app.closed {
            break;
        }
        let markers = match change {
            Change::None => continue,
            Change::Typed | Change::Moved => canvas.show(app.rows(), canvas.waveform)?,
            Change::Shown => canvas.show(app.rows(), DU)?,
            Change::Flash => canvas.flash(app.rows())?,
        };
        let sent = now_micros();
        if change == Change::Typed {
            last_typed = sent;
            canvas.set_caret(None)?;
        } else {
            canvas.set_caret(app.caret())?;
        }
        if let (Some(&marker), Some(pressed)) = (markers.last(), first) {
            let _ = tx.send((marker, pressed, sent));
        }
    }

    if !app.finish_note() {
        println!("closed without saving everything");
    }
    app.stop_pairing();
    save_latency(&samples.lock().unwrap());
    canvas.screen.clear()
}

fn bench(mut canvas: Canvas) -> io::Result<()> {
    let text = "the quick brown fox jumps over the lazy dog. ";
    let (width, height) = (canvas.screen.width as i32, canvas.screen.height as i32);
    let waiter = canvas.screen.waiter();
    let page = |lines: &[&str]| {
        let mut rows: Vec<Row> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let mut row = Row::new(100 + i as i32 * 62, 62, 44);
            row.text(84, Face::Body, line);
            rows.push(row);
        }
        let end = 100 + lines.len() as i32 * 62;
        rows.insert(0, Row::new(0, 100, 0));
        rows.push(Row::new(end, height - end, 0));
        rows
    };
    canvas.flash(page(&["Measuring the screen.", "It goes back to the home screen by itself."]))?;
    std::thread::sleep(Duration::from_secs(2));
    let mut failed = 0;
    for (name, waveform) in [("A2", A2), ("DU", DU)] {
        println!("measuring {name}, {width} pixels wide");
        canvas.flash(page(&["", "", ""]))?;
        std::thread::sleep(Duration::from_secs(1));

        let (mut call, mut done) = (Vec::new(), Vec::new());
        for i in 1..=text.len() {
            let start = now_micros();
            let markers = canvas.show(page(&[&text[..i], "", ""]), waveform)?;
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
        for i in 1..=text.len() {
            let start = now_micros();
            if let Some(&m) = canvas.show(page(&[text, "", &text[..i]]), waveform)?.last() {
                let _ = tx.send((m, start));
            }
            alive();
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(tx);
        summary(&format!("{name} at 20 keys/s, finished"), reader.join().unwrap());
        std::thread::sleep(Duration::from_secs(2));
    }
    canvas.screen.clear()
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut waveform = A2;
    let (mut notes, mut buffers) = ("writing".to_string(), "buffers".to_string());
    let (mut paired_file, mut pair_command, mut simulate, mut benchmark) = (None, None, None, false);
    let (mut test_input, mut fake_screen) = (None, None);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(io::Error::new(io::ErrorKind::InvalidInput, format!("{arg} needs a value")));
        match arg.as_str() {
            "--waveform" => waveform = if value()? == "du" { DU } else { A2 },
            "--notes" => notes = value()?,
            "--buffers" => buffers = value()?,
            "--pair-command" => pair_command = Some(value()?),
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
        let mut text = String::new();
        io::stdin().read_to_string(&mut text)?;
        let mut canvas = Canvas::new(Screen::simulated(1236, 1648), waveform);
        let mut editor = Editor::new("", 1236, 0, 1648, 0);
        let start = now_micros();
        for c in text.chars() {
            editor.doc.insert(c);
            editor.follow();
            canvas.show(editor.rows(), waveform)?;
        }
        println!("{} us per key", (now_micros() - start) / text.chars().count().max(1) as i64);
        canvas.set_caret(editor.caret())?;
        return canvas.screen.save_pgm(&out);
    }
    start_watchdog();
    let screen = match fake_screen {
        Some(file) => Screen::fake(&file)?,
        None => Screen::open("/dev/fb0")?,
    };
    let size = (screen.width, screen.height);
    let canvas = Canvas::new(screen, waveform);
    if benchmark {
        return bench(canvas);
    }
    let store = store::Store::open(&notes, &buffers)?;
    run(canvas, App::new(size, store, pair_command, today), paired_file, test_input.as_deref())
}
