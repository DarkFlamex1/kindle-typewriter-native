//! The sheet that lists keyboards nearby and pairs with one. The helper that
//! uses Bluetooth runs only while this is open: dropping it ends the helper.

use crate::canvas::{Ink, Item, Row, CROSS_SIZE};
use crate::editor::MARGIN;
use crate::font::{fit, width, Face};
use crate::input::Action;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const HEAD_H: i32 = 100;
const DEVICE_H: i32 = 92;
const FOOT_H: i32 = 84;
const MOST: usize = 7;
pub const HEIGHT: i32 = HEAD_H + MOST as i32 * DEVICE_H + FOOT_H;
/// One search takes about ten seconds. After this many, wait to be asked.
const SEARCHES: u32 = 12;

struct Found {
    address: String,
    kind: String,
    name: String,
    paired: bool,
}

#[derive(PartialEq, Debug)]
enum Step {
    Searching,
    /// Nothing is running until a tap
    Resting(String),
    Pairing,
    /// The keyboard shows this code, if it is the right one
    Confirm(String),
    /// To be typed on the keyboard
    Type(String),
    Paired,
    /// The helper is gone
    Broken(String),
}

#[derive(PartialEq, Debug)]
pub enum Outcome {
    Nothing,
    Changed,
    Close,
    /// This one is now known to the Kindle
    Paired(String),
    Connected,
}

pub struct Picker {
    command: String,
    helper: Option<(Child, ChildStdin, ChildStdout)>,
    unread: Vec<u8>,
    /// The names of keyboards in use. These are listed first.
    pub connected: Vec<String>,
    found: Vec<Found>,
    /// Counts only the ones below those
    chosen: usize,
    target: String,
    /// A paired device that was tapped once
    sure: Option<String>,
    step: Step,
    searches: u32,
}

impl Picker {
    pub fn open(command: &str, connected: Vec<String>) -> Picker {
        let mut picker = Picker {
            command: command.to_string(),
            helper: None,
            unread: Vec::new(),
            connected,
            found: Vec::new(),
            chosen: 0,
            target: String::new(),
            sure: None,
            step: Step::Searching,
            searches: 0,
        };
        picker.start();
        picker
    }

    fn start(&mut self) {
        self.stop();
        self.unread.clear();
        self.searches = 0;
        self.step = Step::Searching;
        let child = Command::new("sh")
            .arg("-c")
            .arg(format!("exec {}", self.command))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        match child {
            Ok(mut child) => {
                let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
                unsafe { libc::fcntl(output.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
                self.helper = Some((child, input, output));
            }
            Err(e) => self.step = Step::Broken(format!("The search did not start: {e}")),
        }
    }

    /// Closing its input asks the helper to end, which also stops the search.
    fn stop(&mut self) {
        let Some((mut child, input, _output)) = self.helper.take() else { return };
        drop(input);
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }

    pub fn fd(&self) -> Option<RawFd> {
        self.helper.as_ref().map(|h| h.2.as_raw_fd())
    }

    fn send(&mut self, line: &str) {
        if let Some((_, input, _)) = &mut self.helper {
            // If this fails, the helper has ended, and `read` finds out.
            let _ = input.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// Call when there is something to read.
    pub fn read(&mut self) -> Vec<Outcome> {
        let mut out = Vec::new();
        let mut ended = false;
        if let Some((_, _, output)) = &mut self.helper {
            let mut buf = [0; 4096];
            loop {
                match output.read(&mut buf) {
                    Ok(0) => ended = true,
                    Ok(n) => {
                        self.unread.extend_from_slice(&buf[..n]);
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => ended = e.kind() != io::ErrorKind::WouldBlock,
                }
                break;
            }
        }
        while let Some(end) = self.unread.iter().position(|&c| c == b'\n') {
            let line: Vec<u8> = self.unread.drain(..=end).collect();
            out.push(self.line(String::from_utf8_lossy(&line[..end]).trim_end()));
        }
        if ended {
            self.stop();
            if !matches!(self.step, Step::Broken(_)) {
                self.step = Step::Broken("The search stopped".to_string());
            }
            out.push(Outcome::Changed);
        }
        out
    }

    fn line(&mut self, line: &str) -> Outcome {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "scanning" => self.searches += 1,
            "scanned" if self.step == Step::Searching => {
                if self.searches < SEARCHES {
                    self.send("scan");
                } else {
                    self.step = Step::Resting("Tap here to search again".to_string());
                    return Outcome::Changed;
                }
            }
            "device" => return self.device(rest),
            "confirm" => self.step = Step::Confirm(rest.to_string()),
            "type" => self.step = Step::Type(rest.to_string()),
            "paired" => {
                self.step = Step::Paired;
                return Outcome::Paired(rest.to_string());
            }
            "connected" if rest == self.target => return Outcome::Connected,
            "failed" => self.step = Step::Resting(format!("{rest}. Tap here to search again")),
            "error" => self.step = Step::Broken(rest.to_string()),
            _ => return Outcome::Nothing,
        }
        if matches!(word, "scanning" | "scanned" | "connected") { Outcome::Nothing } else { Outcome::Changed }
    }

    /// Phones, headphones and the like are left out. A Low Energy keyboard may
    /// not say what it is, so those are listed if they have a name.
    fn device(&mut self, text: &str) -> Outcome {
        let mut parts = text.splitn(5, ' ');
        let mut next = || parts.next().unwrap_or("").to_string();
        let (address, class, kind, paired, name) = (next(), next(), next(), next(), next());
        let class = u32::from_str_radix(&class, 16).unwrap_or(0);
        let keyboard = class >> 8 & 0x1F == 5 && class & 0x40 != 0;
        let name = name.trim().to_string();
        if !keyboard && (class & 0x1FFF != 0 || name.is_empty()) {
            return Outcome::Nothing;
        }
        let paired = paired == "1";
        if let Some(old) = self.found.iter_mut().find(|f| f.address == address) {
            // The name often comes later than the rest.
            if (name.is_empty() || old.name == name) && old.paired == paired {
                return Outcome::Nothing;
            }
            if !name.is_empty() {
                old.name = name;
            }
            old.paired = paired;
        } else if self.found.len() < MOST {
            // New ones go to the end, so nothing moves away under a finger.
            self.found.push(Found { address, kind, name, paired });
        } else {
            return Outcome::Nothing;
        }
        Outcome::Changed
    }

    /// The ones found, without those in use
    fn others(&self) -> impl Iterator<Item = &Found> {
        let in_use = |f: &&Found| !(f.paired && self.connected.contains(&f.name));
        self.found.iter().filter(in_use).take(MOST.saturating_sub(self.connected.len()))
    }

    fn choose(&mut self, i: usize) -> Outcome {
        let Some(found) = self.others().nth(i) else { return Outcome::Nothing };
        if !matches!(self.step, Step::Searching | Step::Resting(_)) {
            return Outcome::Nothing;
        }
        if found.paired && self.sure.as_ref() != Some(&found.address) {
            self.sure = Some(found.address.clone());
            self.chosen = i;
            return Outcome::Changed;
        }
        let command = if found.paired { "again" } else { "pair" };
        let line = format!("{command} {} {}", found.address, found.kind);
        self.target = found.address.clone();
        self.chosen = i;
        self.sure = None;
        self.step = Step::Pairing;
        self.send(&line);
        Outcome::Changed
    }

    fn answer(&mut self, yes: bool) -> Outcome {
        match self.step {
            Step::Confirm(_) => {
                self.send(if yes { "yes" } else { "no" });
                self.step = Step::Pairing;
            }
            Step::Type(_) | Step::Pairing if !yes => self.send("cancel"),
            _ => return Outcome::Nothing,
        }
        Outcome::Changed
    }

    fn search(&mut self) -> Outcome {
        match self.step {
            Step::Broken(_) => self.start(),
            Step::Resting(_) => {
                self.step = Step::Searching;
                self.searches = 0;
                self.send("scan");
            }
            _ => return Outcome::Nothing,
        }
        Outcome::Changed
    }

    pub fn key(&mut self, action: Action) -> Outcome {
        let last = self.others().count().saturating_sub(1);
        match action {
            Action::Escape => return Outcome::Close,
            Action::Up => self.chosen = self.chosen.saturating_sub(1),
            Action::Down => self.chosen = (self.chosen + 1).min(last),
            Action::Char('\n') if matches!(self.step, Step::Confirm(_)) => return self.answer(true),
            Action::Char('\n') => return self.choose(self.chosen),
            _ => return Outcome::Nothing,
        }
        self.sure = None;
        Outcome::Changed
    }

    /// `y` is from the top of the sheet. Above it is outside, which closes.
    pub fn tap(&mut self, x: i32, y: i32, screen_width: i32) -> Outcome {
        if y < 0 || (y < HEAD_H && x >= screen_width - 200) {
            return Outcome::Close;
        }
        if y < HEAD_H {
            return Outcome::Nothing;
        }
        if matches!(self.step, Step::Confirm(_) | Step::Type(_) | Step::Pairing) {
            if y < HEIGHT - FOOT_H - DEVICE_H {
                return Outcome::Nothing;
            }
            return self.answer(x < screen_width / 2);
        }
        if y >= HEIGHT - FOOT_H {
            return self.search();
        }
        // A tap on one in use does nothing.
        match (((y - HEAD_H) / DEVICE_H) as usize).checked_sub(self.connected.len()) {
            Some(i) => self.choose(i),
            None => Outcome::Nothing,
        }
    }

    /// Rows for the sheet, from `top` to the bottom of the screen.
    pub fn rows(&self, top: i32, screen_width: i32, bottom: i32) -> Vec<Row> {
        let mut head = Row::new(top, HEAD_H, 64);
        head.bar(0, screen_width, 3, 64);
        head.text(MARGIN, Face::Bold, "Keyboards");
        head.items.push(Item { x: screen_width - MARGIN - CROSS_SIZE, ink: Ink::Cross(14) });
        let mut rows = vec![head];
        let space = screen_width - 2 * MARGIN;
        let foot = bottom - FOOT_H;
        let mut y = top + HEAD_H;

        let code = match &self.step {
            Step::Confirm(code) => Some((code.as_str(), "Does the keyboard show this code?")),
            Step::Type(code) => Some((code.as_str(), "Type this code on the keyboard, then press Enter.")),
            Step::Pairing => Some(("", "Pairing. This can take a while.")),
            Step::Paired => Some(("", "Paired. Waiting for it to connect.")),
            _ => None,
        };
        if let Some((code, text)) = code {
            let name = self.found.iter().find(|f| f.address == self.target).map_or("", |f| f.label());
            for (h, base, face, text) in
                [(DEVICE_H, 58, Face::Body, name), (150, 100, Face::H1, code), (DEVICE_H, 50, Face::Ui, text)]
            {
                let mut row = Row::new(y, h, base);
                row.text(MARGIN, face, &fit(text, face, space));
                rows.push(row);
                y += h;
            }
            rows.push(Row::new(y, foot - DEVICE_H - y, 0));
            let mut row = Row::new(foot - DEVICE_H, DEVICE_H, 58);
            if matches!(self.step, Step::Confirm(_)) {
                row.text(MARGIN, Face::Bold, "Yes, pair");
            }
            if self.step != Step::Paired {
                row.text(screen_width - MARGIN - width(Face::Bold, "Cancel"), Face::Bold, "Cancel");
            }
            rows.push(row);
            rows.push(Row::new(foot, FOOT_H, 0));
            return rows;
        }

        let in_use = self.connected.iter().take(MOST).map(|name| (name.as_str(), "Connected", false));
        let others = self.others().enumerate().map(|(i, found)| {
            let note = if self.sure.as_ref() == Some(&found.address) {
                "Tap again to pair from scratch"
            } else if found.paired {
                "Paired"
            } else {
                ""
            };
            // Only a keyboard can move this.
            (found.label(), note, i == self.chosen && !self.connected.is_empty())
        });
        for (name, note, chosen) in in_use.chain(others) {
            let mut row = Row::new(y, DEVICE_H, 58);
            let note_x = screen_width - MARGIN - width(Face::Ui, note);
            row.text(MARGIN, Face::Body, &fit(name, Face::Body, note_x - MARGIN - 30));
            row.text(note_x, Face::Ui, note);
            if chosen {
                row.bar(MARGIN - 32, 8, 44, 38);
            }
            rows.push(row);
            y += DEVICE_H;
        }
        rows.push(Row::new(y, foot - y, 0));
        let status = match &self.step {
            Step::Broken(why) => format!("{why}. Tap here to try again"),
            Step::Resting(text) => text.clone(),
            _ => "Searching. Put the keyboard in pairing mode.".to_string(),
        };
        let mut row = Row::new(foot, FOOT_H, 42);
        row.text(MARGIN, Face::Ui, &fit(&status, Face::Ui, space));
        rows.push(row);
        rows
    }
}

impl Found {
    fn label(&self) -> &str {
        if self.name.is_empty() { &self.address } else { &self.name }
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 1236;

    fn picker() -> Picker {
        let mut p = Picker::open("cat >/dev/null", Vec::new());
        p.line("scanning");
        p
    }

    fn row(i: i32) -> i32 {
        HEAD_H + i * DEVICE_H + 40
    }

    #[test]
    fn lists_keyboards_and_nothing_else() {
        let mut p = picker();
        assert_eq!(p.line("device AA:00:00:00:00:01 002540 1 0 "), Outcome::Changed);
        assert_eq!(p.line("device AA:00:00:00:00:01 002540 1 0 My Keys 2"), Outcome::Changed);
        assert_eq!(p.line("device AA:00:00:00:00:01 002540 1 0 My Keys 2"), Outcome::Nothing);
        for other in ["5a020c 1 0 Phone", "240404 1 0 Headphones", "000580 1 0 Mouse", "000000 2 0 ", "00010c 1 0 PC"] {
            assert_eq!(p.line(&format!("device AA:00:00:00:00:02 {other}")), Outcome::Nothing, "{other}");
        }
        assert_eq!(p.line("device AA:00:00:00:00:03 000000 2 0 MX Keys"), Outcome::Changed);
        assert_eq!(p.found.iter().map(|f| f.label()).collect::<Vec<_>>(), ["My Keys 2", "MX Keys"]);
    }

    #[test]
    fn a_paired_one_needs_a_second_tap() {
        let mut p = picker();
        p.line("device AA:00:00:00:00:01 002540 1 1 Laptop");
        assert_eq!(p.tap(300, row(0), W), Outcome::Changed);
        assert_eq!(p.step, Step::Searching);
        p.tap(300, row(0), W);
        assert_eq!(p.step, Step::Pairing);
    }

    #[test]
    fn one_in_use_is_listed_first_and_only_once() {
        let mut p = picker();
        p.connected = vec!["Laptop".to_string()];
        p.line("device AA:00:00:00:00:01 002540 1 1 Laptop");
        p.line("device AA:00:00:00:00:02 002540 1 0 Keys");
        assert_eq!(p.others().map(|f| f.label()).collect::<Vec<_>>(), ["Keys"]);
        assert_eq!(p.tap(300, row(0), W), Outcome::Nothing);
        p.tap(300, row(1), W);
        assert_eq!(p.target, "AA:00:00:00:00:02");
        for i in 3..9 {
            p.line(&format!("device AA:00:00:00:00:0{i} 000540 1 0 More"));
        }
        assert_eq!(p.others().count(), MOST - 1);
    }

    #[test]
    fn asks_about_a_code() {
        let mut p = picker();
        p.line("device AA:00:00:00:00:01 002540 1 0 Keys");
        p.tap(300, row(0), W);
        p.line("confirm 042817");
        assert_eq!(p.step, Step::Confirm("042817".into()));
        assert_eq!(p.tap(300, 300, W), Outcome::Nothing, "a stray tap is not an answer");
        p.tap(200, HEIGHT - FOOT_H - 40, W);
        assert_eq!(p.step, Step::Pairing);
        assert_eq!(p.line("paired AA:00:00:00:00:01"), Outcome::Paired("AA:00:00:00:00:01".into()));
        assert_eq!(p.line("connected AA:00:00:00:00:09"), Outcome::Nothing);
        assert_eq!(p.line("connected AA:00:00:00:00:01"), Outcome::Connected);
    }

    #[test]
    fn closes_from_outside_the_cross_and_escape() {
        let mut p = picker();
        assert_eq!(p.tap(300, -5, W), Outcome::Close);
        assert_eq!(p.tap(W - 90, 50, W), Outcome::Close);
        assert_eq!(p.tap(300, 50, W), Outcome::Nothing);
        assert_eq!(p.key(Action::Escape), Outcome::Close);
    }

    #[test]
    fn rests_after_a_while() {
        let mut p = picker();
        for _ in 1..SEARCHES {
            p.line("scanned");
            p.line("scanning");
        }
        assert_eq!(p.step, Step::Searching);
        p.line("scanned");
        assert!(matches!(p.step, Step::Resting(_)));
        p.tap(300, HEIGHT - 40, W);
        assert_eq!(p.step, Step::Searching);
    }

    #[test]
    fn rows_fill_the_sheet() {
        let mut p = picker();
        for i in 0..9 {
            p.line(&format!("device AA:00:00:00:00:0{i} 000540 1 0 Keys"));
        }
        for step in [Step::Searching, Step::Pairing, Step::Paired, Step::Type("1234".into()), Step::Broken("x".into())] {
            p.step = step;
            let mut y = 700;
            for row in p.rows(700, W, 700 + HEIGHT) {
                assert_eq!(row.y, y);
                assert!(row.h >= 0);
                y += row.h;
            }
            assert_eq!(y, 700 + HEIGHT);
        }
    }
}
