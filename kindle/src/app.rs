//! The screens and what keys and taps do in them. Draws nothing itself: it
//! describes the rows, so it can be tested on any computer.

use crate::canvas::{Ink, Item, Row, CROSS_SIZE};
use crate::editor::{Editor, MARGIN};
use crate::font::{fit, width, Face};
use crate::input::{Action, Gesture};
use crate::picker::{self, Outcome, Picker};
use crate::store::{name_char, Saver, Store, LOOSE};
use std::collections::HashSet;
use std::process::{Child, Command};
use std::time::Duration;

/// The bar and the footer have their own space, so they never cover text.
const TOP: i32 = 100;
const FOOT: i32 = 60;
const NOTE_H: i32 = 92;
/// Height and baseline of the title of a note
const TITLE: (i32, i32) = (124, 80);
const LONGEST_TITLE: usize = 40;
const LONGEST_PASSWORD: usize = 40;
const CLOSE_W: i32 = 200;

/// Saved at this pause in typing, and this often without one
const SAVE_PAUSE: i64 = 1_000_000;
const SAVE_EVERY: i64 = 5_000_000;
const FINISH: Duration = Duration::from_secs(8);

/// How much has to be redrawn, from least to most.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum Change {
    None,
    /// Text was typed. The caret waits for a pause.
    Typed,
    Moved,
    /// Something other than text, drawn with less ghosting
    Shown,
    Flash,
}

struct Note {
    name: String,
    /// What is typed so far while the title is edited
    title: Option<String>,
    /// New, and still called after the date
    unnamed: bool,
    editor: Editor,
    bar: bool,
    /// As shown. It follows in `tick`, once the letter itself is on its way.
    words: usize,
    /// `edits` that were last handed to the saver
    saved: u64,
    first_unsaved: i64,
    last_edit: i64,
}

struct Vault {
    /// `None` for the notes outside any vault
    name: Option<String>,
    locked: bool,
}

/// What is being typed about a vault
enum Question {
    /// The password of this vault
    Unlock(String),
    Name,
    /// A password for the new vault of this name
    Password(String),
    /// The same one again, to catch typing mistakes
    Again(String, String),
}

enum View {
    Vaults { vaults: Vec<Vault>, chosen: usize },
    Ask { question: Question, typed: String },
    Notes { names: Vec<String>, chosen: usize },
    Note(Box<Note>),
}

pub struct App {
    width: i32,
    height: i32,
    /// The whole notes folder
    root: Store,
    /// The vault that is shown, or `root`
    store: Store,
    vault: Option<String>,
    /// Vaults whose password was given. Forgotten when the app ends.
    unlocked: HashSet<String>,
    saver: Saver,
    view: View,
    message: Option<String>,
    /// The names of those that are connected
    keyboards: Vec<String>,
    pair_command: Option<String>,
    pairing: Option<Child>,
    /// Starts the helper that finds keyboards
    picker_command: Option<String>,
    picker: Option<Picker>,
    save_failed: bool,
    pub closed: bool,
    today: fn() -> String,
}

impl App {
    pub fn new(
        size: (usize, usize),
        store: Store,
        pair_command: Option<String>,
        picker_command: Option<String>,
        today: fn() -> String,
    ) -> App {
        let message = match store.recover_all() {
            Ok(found) if found.is_empty() => None,
            Ok(found) => {
                // Names inside a locked vault are not for everyone to see.
                let names: Vec<String> = found
                    .into_iter()
                    .map(|(vault, name)| match vault {
                        Some(vault) if store.locked(&vault) => format!("a note in {vault}"),
                        Some(vault) => format!("{vault}/{name}"),
                        None => name,
                    })
                    .collect();
                Some(format!("Recovered {}", names.join(", ")))
            }
            Err(e) => Some(format!("Could not check for lost text: {e}")),
        };
        let mut app = App {
            width: size.0 as i32,
            height: size.1 as i32,
            saver: Saver::start(store.clone()),
            root: store.clone(),
            store,
            vault: None,
            unlocked: HashSet::new(),
            view: View::Vaults { vaults: Vec::new(), chosen: 0 },
            message: None,
            keyboards: Vec::new(),
            pair_command,
            pairing: None,
            picker_command,
            picker: None,
            save_failed: false,
            closed: false,
            today,
        };
        app.show_vaults(None);
        app.message = message.or(app.message.take());
        app.pair();
        app
    }

    /// `last` is the vault to put the marker on.
    fn show_vaults(&mut self, last: Option<Option<String>>) {
        let names = self.root.vaults().unwrap_or_else(|e| {
            self.message = Some(format!("Could not read the vaults: {e}"));
            Vec::new()
        });
        let mut vaults = vec![Vault { name: None, locked: false }];
        vaults.extend(names.into_iter().map(|name| {
            let locked = self.root.locked(&name) && !self.unlocked.contains(&name);
            Vault { name: Some(name), locked }
        }));
        let chosen = last.and_then(|l| vaults.iter().position(|v| v.name == l)).map_or(1, |i| i + 1);
        self.view = View::Vaults { vaults, chosen };
    }

    fn ask(&mut self, question: Question) -> Change {
        self.view = View::Ask { question, typed: String::new() };
        Change::Flash
    }

    /// Shows the notes of a vault, or asks for its password first.
    fn enter(&mut self, vault: Option<String>) -> Change {
        self.message = None;
        let store = match &vault {
            None => Ok(self.root.clone()),
            Some(name) if self.root.locked(name) && !self.unlocked.contains(name) => {
                return self.ask(Question::Unlock(name.clone()));
            }
            Some(name) => self.root.vault(name),
        };
        match store {
            Ok(store) => {
                self.saver.switch(store.clone());
                self.store = store;
                self.vault = vault;
                self.show_notes(None);
            }
            Err(e) => {
                self.show_vaults(Some(vault));
                self.message = Some(format!("Could not open the vault: {e}"));
            }
        }
        Change::Flash
    }

    /// Enter was pressed on a question.
    fn answer(&mut self) -> Change {
        let View::Ask { question, typed } = &mut self.view else { return Change::None };
        let typed = std::mem::take(typed);
        match question {
            Question::Unlock(name) => {
                let name = name.clone();
                if !self.root.unlocks(&name, &typed) {
                    self.message = Some("Wrong password".to_string());
                    return Change::Shown;
                }
                self.unlocked.insert(name.clone());
                self.enter(Some(name))
            }
            Question::Name if typed.is_empty() => Change::None,
            Question::Name => self.ask(Question::Password(typed)),
            Question::Password(name) => {
                let name = name.clone();
                self.message = None;
                if typed.is_empty() {
                    self.create_vault(&name, "")
                } else {
                    self.ask(Question::Again(name, typed))
                }
            }
            Question::Again(name, password) => {
                let (name, password) = (name.clone(), password.clone());
                if typed != password {
                    self.message = Some("The passwords differ. Try again.".to_string());
                    return self.ask(Question::Password(name));
                }
                self.create_vault(&name, &password)
            }
        }
    }

    fn create_vault(&mut self, name: &str, password: &str) -> Change {
        match self.root.create_vault(name, password) {
            Ok(name) => {
                // Whoever just set the password need not type it again.
                self.unlocked.insert(name.clone());
                self.enter(Some(name))
            }
            Err(e) => {
                self.show_vaults(None);
                self.message = Some(format!("Could not make a vault: {e}"));
                Change::Flash
            }
        }
    }

    fn ask_key(&mut self, action: Action) -> Change {
        if action == Action::Char('\n') {
            return self.answer();
        }
        let View::Ask { question, typed } = &mut self.view else { return Change::None };
        match action {
            Action::Char(c) if matches!(question, Question::Name) => match name_char(c) {
                Some(c) if typed.chars().count() < LONGEST_TITLE => typed.push(c),
                _ => return Change::None,
            },
            Action::Char(c) if !c.is_control() && typed.chars().count() < LONGEST_PASSWORD => typed.push(c),
            Action::Backspace => drop(typed.pop()),
            Action::DeleteWord => typed.clear(),
            _ => return Change::None,
        }
        // The footer changes too when it had a message.
        if self.message.take().is_some() { Change::Shown } else { Change::Typed }
    }

    fn show_notes(&mut self, last: Option<&str>) {
        let names = self.store.list().unwrap_or_else(|e| {
            self.message = Some(format!("Could not read the notes: {e}"));
            Vec::new()
        });
        let chosen = last.and_then(|l| names.iter().position(|n| n == l)).map_or(0, |i| i + 1);
        self.view = View::Notes { names, chosen };
    }

    fn open(&mut self, name: String) {
        match self.store.load(&name) {
            Ok(text) => {
                self.message = None;
                self.saver.opened(&name, &text);
                let editor = Editor::new(&text, self.width, TOP, self.height - FOOT, TITLE.0);
                let (words, saved) = (editor.doc.words(), editor.doc.edits);
                self.view = View::Note(Box::new(Note {
                    name,
                    title: None,
                    unnamed: false,
                    editor,
                    bar: false,
                    words,
                    saved,
                    first_unsaved: 0,
                    last_edit: 0,
                }));
            }
            Err(e) => {
                self.show_notes(Some(&name));
                self.message = Some(format!("Could not open {name}: {e}"));
            }
        }
    }

    /// Opens a new note, ready to be named.
    fn create(&mut self) -> Change {
        match self.store.create(&(self.today)()) {
            Ok(name) => {
                self.open(name);
                if let View::Note(note) = &mut self.view {
                    note.unnamed = true;
                    note.edit_title(String::new());
                }
            }
            Err(e) => {
                self.show_notes(None);
                self.message = Some(format!("Could not make a note: {e}"));
            }
        }
        Change::Flash
    }

    /// Ends editing the title and renames the file after it.
    fn finish_title(&mut self) {
        let View::Note(note) = &mut self.view else { return };
        note.editor.active = true;
        let Some(title) = note.title.take() else { return };
        if title.is_empty() || title == note.name || !self.flush() {
            return;
        }
        let View::Note(note) = &mut self.view else { return };
        match self.store.rename(&note.name, &title) {
            Ok(name) => {
                self.saver.opened(&name, &note.editor.doc.to_text());
                note.name = name;
                note.unnamed = false;
            }
            Err(e) => self.message = Some(format!("Could not rename: {e}")),
        }
    }

    /// Puts the open note on the disk. False if that failed.
    fn flush(&mut self) -> bool {
        let View::Note(note) = &mut self.view else { return true };
        if note.editor.doc.edits != note.saved || self.save_failed {
            note.saved = note.editor.doc.edits;
            self.saver.save(&note.name, note.editor.doc.to_text());
        }
        match self.saver.finish(FINISH) {
            Ok(()) => {
                self.saver.closed(&note.name);
                self.save_failed = false;
                self.message = None;
                true
            }
            Err(e) => {
                self.save_failed = true;
                self.message = Some(format!("Not saved: {e}"));
                false
            }
        }
    }

    /// Call before leaving a note. False if it couldn't be saved.
    pub fn finish_note(&mut self) -> bool {
        if !self.flush() {
            return false;
        }
        self.finish_title();
        if let View::Note(note) = &self.view {
            // Opened by mistake, or not used after all
            if note.unnamed && note.editor.doc.to_text().is_empty() {
                self.store.remove_empty(&note.name);
            }
        }
        true
    }

    fn back(&mut self) -> Change {
        // Stay with text that would be lost.
        if !self.finish_note() {
            return Change::Shown;
        }
        match &self.view {
            View::Vaults { .. } => return Change::None,
            View::Note(note) => {
                let name = note.name.clone();
                self.show_notes(Some(&name));
            }
            View::Notes { .. } => {
                self.message = None;
                self.show_vaults(Some(self.vault.clone()));
            }
            View::Ask { question, .. } => {
                let vault = match question {
                    Question::Unlock(name) => Some(Some(name.clone())),
                    _ => None,
                };
                self.message = None;
                self.show_vaults(vault);
            }
        }
        Change::Flash
    }

    fn close(&mut self) -> Change {
        // The second time it closes anyway, or a full disk could trap you here.
        let warned = self.save_failed;
        self.closed = self.finish_note() || warned;
        Change::Shown
    }

    /// Ends the pairing script, which writes its log when it is told to stop.
    pub fn stop_pairing(&mut self) {
        if let Some(mut child) = self.pairing.take() {
            unsafe { libc::kill(child.id() as _, libc::SIGTERM) };
            std::thread::spawn(move || child.wait());
        }
    }

    fn pair(&mut self) {
        if let Some(command) = &self.pair_command {
            match Command::new("sh").arg("-c").arg(format!("exec {command}")).spawn() {
                Ok(child) => self.pairing = Some(child),
                Err(e) => println!("pairing did not start: {e}"),
            }
        }
    }

    pub fn has_keyboard(&self) -> bool {
        !self.keyboards.is_empty()
    }

    pub fn set_keyboards<'a>(&mut self, names: impl Iterator<Item = &'a str> + Clone) -> Change {
        if names.clone().eq(self.keyboards.iter().map(|k| k.as_str())) {
            return Change::None;
        }
        let more = names.clone().count() > self.keyboards.len();
        self.keyboards = names.map(str::to_string).collect();
        if more {
            self.picker = None;
        } else if let Some(picker) = &mut self.picker {
            picker.connected = self.keyboards.clone();
        }
        Change::Shown
    }

    fn open_picker(&mut self) -> Change {
        let Some(command) = &self.picker_command else { return Change::None };
        let picker = Picker::open(command, self.keyboards.clone());
        // The script tries to pair too, and would be in the way.
        self.stop_pairing();
        self.message = None;
        self.picker = Some(picker);
        Change::Shown
    }

    /// Closes the picker if that is open.
    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    fn picked(&mut self, outcome: Outcome) -> Change {
        match outcome {
            Outcome::Nothing => return Change::None,
            Outcome::Changed => {}
            Outcome::Close | Outcome::Connected => self.picker = None,
            Outcome::Paired(address) => {
                // From now on it connects by itself, and pair.sh leaves it alone.
                let saved = std::fs::write("keyboard.txt", address + "\n").and_then(|_| std::fs::write("paired", ""));
                if let Err(e) = saved {
                    println!("could not remember the keyboard: {e}");
                }
            }
        }
        Change::Shown
    }

    /// Has something to read while the picker is open.
    pub fn picker_fd(&self) -> Option<std::os::fd::RawFd> {
        self.picker.as_ref()?.fd()
    }

    pub fn read_picker(&mut self) -> Change {
        let outcomes = self.picker.as_mut().map(|p| p.read()).unwrap_or_default();
        let mut change = Change::None;
        for outcome in outcomes {
            if self.picked(outcome) == Change::Shown {
                change = Change::Shown;
            }
        }
        change
    }

    fn notes_per_page(&self) -> usize {
        ((self.height - TOP - FOOT) / NOTE_H) as usize
    }

    /// Row 0 of a list makes something new.
    fn choose(&mut self, index: usize) -> Change {
        match &self.view {
            View::Vaults { .. } if index == 0 => {
                self.message = None;
                self.ask(Question::Name)
            }
            View::Vaults { vaults, .. } => match vaults.get(index - 1) {
                Some(vault) => {
                    let name = vault.name.clone();
                    self.enter(name)
                }
                None => Change::None,
            },
            View::Notes { .. } if index == 0 => self.create(),
            View::Notes { names, .. } => match names.get(index - 1).cloned() {
                Some(name) => {
                    self.open(name);
                    Change::Flash
                }
                None => Change::None,
            },
            _ => Change::None,
        }
    }

    /// The marker of the list that is shown, and the row it can go down to.
    fn list(&mut self) -> Option<(&mut usize, usize)> {
        match &mut self.view {
            View::Vaults { vaults, chosen } => Some((chosen, vaults.len())),
            View::Notes { names, chosen } => Some((chosen, names.len())),
            _ => None,
        }
    }

    pub fn key(&mut self, action: Action, now: i64) -> Change {
        match action {
            Action::Quit => return self.close(),
            Action::Refresh => return Change::Flash,
            _ if self.picker.is_some() => {
                let outcome = self.picker.as_mut().map_or(Outcome::Nothing, |p| p.key(action));
                return self.picked(outcome);
            }
            Action::Escape => return self.back(),
            Action::New => {
                return match self.view {
                    View::Vaults { .. } => self.choose(0),
                    View::Ask { .. } => Change::None,
                    _ => {
                        if self.finish_note() { self.create() } else { Change::Shown }
                    }
                };
            }
            _ => {}
        }
        let per_page = self.notes_per_page();
        if let Some((chosen, last)) = self.list() {
            let old = *chosen;
            match action {
                Action::Up => *chosen = old.saturating_sub(1),
                Action::Down => *chosen = (old + 1).min(last),
                Action::PageUp => *chosen = old.saturating_sub(per_page),
                Action::PageDown => *chosen = (old + per_page).min(last),
                Action::Home(_) => *chosen = 0,
                Action::End(_) => *chosen = last,
                Action::Char('\n') => return self.choose(old),
                _ => {}
            }
            return match *chosen {
                new if new == old => Change::None,
                new if new / per_page != old / per_page => Change::Flash,
                _ => Change::Shown,
            };
        }
        match &mut self.view {
            View::Vaults { .. } | View::Notes { .. } => Change::None,
            View::Ask { .. } => self.ask_key(action),
            View::Note(note) if note.title.is_some() => {
                if matches!(action, Action::Char('\n') | Action::Down | Action::Tab) {
                    note.editor.doc.set_cursor((0, 0));
                    note.bar = false;
                    self.finish_title();
                    return Change::Shown;
                }
                note.title_key(action)
            }
            View::Note(note) if action == Action::Up && note.editor.on_first_line() => {
                let name = note.name.clone();
                note.edit_title(name)
            }
            View::Note(note) => note.key(action, now),
        }
    }

    pub fn gesture(&mut self, gesture: Gesture, now: i64) -> Change {
        match gesture {
            Gesture::Tap(x, y) => match &mut self.picker {
                Some(picker) => {
                    let outcome = picker.tap(x, y - (self.height - picker::HEIGHT), self.width);
                    self.picked(outcome)
                }
                None => self.tap(x, y, now),
            },
            _ if self.picker.is_some() => Change::None,
            Gesture::SwipeUp | Gesture::SwipeDown => {
                let forward = gesture == Gesture::SwipeUp;
                let per_page = self.notes_per_page();
                if let Some((chosen, last)) = self.list() {
                    let page = *chosen / per_page;
                    let to = if forward { page + 1 } else { page.wrapping_sub(1) };
                    if to > last / per_page {
                        return Change::None;
                    }
                    *chosen = to * per_page;
                    return Change::Flash;
                }
                let View::Note(note) = &mut self.view else { return Change::None };
                if note.editor.scroll(forward) { Change::Flash } else { Change::None }
            }
        }
    }

    fn tap(&mut self, x: i32, y: i32, now: i64) -> Change {
        if y < TOP {
            match &mut self.view {
                View::Note(note) if !note.bar => {
                    note.bar = true;
                    return Change::Shown;
                }
                _ => {}
            }
            return if x >= self.width - CLOSE_W {
                self.close()
            } else if x >= self.width / 3 {
                Change::Flash
            } else {
                self.back()
            };
        }
        let in_footer = y >= self.height - FOOT;
        let per_page = self.notes_per_page();
        match &mut self.view {
            View::Vaults { .. } | View::Ask { .. } | View::Notes { .. } if in_footer => self.open_picker(),
            View::Ask { .. } => Change::None,
            View::Vaults { chosen, .. } | View::Notes { chosen, .. } => {
                let row = (y - TOP) / NOTE_H;
                if row as usize >= per_page {
                    return Change::None;
                }
                let index = *chosen / per_page * per_page + row as usize;
                self.choose(index)
            }
            View::Note(note) if note.bar => {
                note.bar = false;
                Change::Shown
            }
            View::Note(_) if in_footer => self.open_picker(),
            View::Note(note) if note.editor.title_shown() && y < TOP + TITLE.0 => {
                if note.title.is_some() {
                    return Change::None;
                }
                let name = note.name.clone();
                note.edit_title(name)
            }
            View::Note(_) => {
                self.finish_title();
                let View::Note(note) = &mut self.view else { return Change::None };
                let before = note.editor.doc.edits;
                note.editor.tap(x, y);
                note.edited(before, now);
                if note.editor.follow() { Change::Flash } else { Change::Moved }
            }
        }
    }

    /// Saving and other things that happen by themselves. Call it often.
    pub fn tick(&mut self, now: i64) -> Change {
        let mut change = Change::None;
        if self.pairing.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.pairing = None;
            change = Change::Shown;
        }
        let View::Note(note) = &mut self.view else { return change };
        if note.words != note.editor.doc.words() {
            note.words = note.editor.doc.words();
            change = Change::Shown;
        }
        let edits = note.editor.doc.edits;
        let due = now - note.last_edit >= SAVE_PAUSE || now - note.first_unsaved >= SAVE_EVERY;
        if edits != note.saved && due {
            note.saved = edits;
            self.saver.save(&note.name, note.editor.doc.to_text());
        } else if self.save_failed && now - note.first_unsaved >= SAVE_EVERY {
            note.first_unsaved = now;
            self.saver.save(&note.name, note.editor.doc.to_text());
        }
        let error = self.saver.error();
        if error.is_some() != self.save_failed {
            self.save_failed = error.is_some();
            self.message = error.map(|e| format!("Not saved: {e}"));
            note.first_unsaved = now;
            change = Change::Shown;
        }
        change
    }

    /// Whether `tick` has something to do soon.
    pub fn unsaved(&self) -> bool {
        matches!(&self.view, View::Note(n) if n.editor.doc.edits != n.saved) || self.save_failed
    }

    pub fn caret(&self) -> Option<(i32, i32)> {
        if self.picker.is_some() {
            return None;
        }
        match &self.view {
            View::Note(note) => match &note.title {
                None => note.editor.caret(),
                Some(title) if note.editor.title_shown() => {
                    let (face, text) = title_look(title, self.width - 2 * MARGIN);
                    Some((MARGIN + width(face, &text), TOP + TITLE.1 + 22))
                }
                Some(_) => None,
            },
            View::Ask { question, typed } => {
                let shown = shown_answer(question, typed, self.width - 2 * MARGIN);
                Some((MARGIN + width(Face::Body, &shown), TOP + NOTE_H + 58 + 12))
            }
            _ => None,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.bar()];
        let end = self.height - FOOT;
        match &self.view {
            View::Note(note) => {
                if note.editor.title_shown() {
                    let mut row = Row::new(TOP, TITLE.0, TITLE.1);
                    // Until something is typed, the name it has now
                    let title = note.title.as_ref().filter(|t| !t.is_empty()).unwrap_or(&note.name);
                    let (face, text) = title_look(title, self.width - 2 * MARGIN);
                    row.text(MARGIN, face, &text);
                    rows.push(row);
                }
                rows.extend(note.editor.rows());
            }
            View::Notes { names, chosen } => {
                self.list_rows(&mut rows, *chosen, names.len(), |row, index| {
                    if index == 0 {
                        row.text(MARGIN, Face::Bold, "+ New note");
                    } else {
                        row.text(MARGIN, Face::Body, &fit(&names[index - 1], Face::Body, self.width - 2 * MARGIN));
                    }
                });
            }
            View::Vaults { vaults, chosen } => {
                self.list_rows(&mut rows, *chosen, vaults.len(), |row, index| {
                    if index == 0 {
                        row.text(MARGIN, Face::H1, "+");
                        return;
                    }
                    let vault = &vaults[index - 1];
                    let name = vault.name.as_deref().unwrap_or(LOOSE);
                    let locked = if vault.locked { "Locked" } else { "" };
                    let space = self.width - 2 * MARGIN - width(Face::Ui, "Locked") - 40;
                    row.text(MARGIN, Face::Body, &fit(name, Face::Body, space));
                    row.text(self.width - MARGIN - width(Face::Ui, locked), Face::Ui, locked);
                });
            }
            View::Ask { question, typed } => {
                let most = self.width - 2 * MARGIN;
                let prompt = match question {
                    Question::Unlock(name) => format!("Password for {name}"),
                    Question::Name => "Name the new vault".to_string(),
                    Question::Password(name) => format!("Password for {name}, or Enter for none"),
                    Question::Again(..) => "Type the password again".to_string(),
                };
                let mut row = Row::new(TOP, NOTE_H, 58);
                row.text(MARGIN, Face::Bold, &fit(&prompt, Face::Bold, most));
                rows.push(row);
                let mut row = Row::new(TOP + NOTE_H, NOTE_H, 58);
                row.text(MARGIN, Face::Body, &shown_answer(question, typed, most));
                rows.push(row);
                rows.push(Row::new(TOP + 2 * NOTE_H, end - TOP - 2 * NOTE_H, 0));
            }
        }
        rows.push(self.footer());
        if let Some(picker) = &self.picker {
            // The sheet covers the lower rows, and part of one.
            let top = self.height - picker::HEIGHT;
            rows.retain(|r| r.y < top);
            if let Some(last) = rows.last_mut() {
                last.h = last.h.min(top - last.y);
            }
            rows.extend(picker.rows(top, self.width, self.height));
        }
        rows
    }

    /// A page of a list with `last + 1` rows, then the space below it.
    fn list_rows(&self, rows: &mut Vec<Row>, chosen: usize, last: usize, fill: impl Fn(&mut Row, usize)) {
        let per_page = self.notes_per_page();
        let first = chosen / per_page * per_page;
        let mut y = TOP;
        for index in first..(first + per_page).min(last + 1) {
            let mut row = Row::new(y, NOTE_H, 58);
            fill(&mut row, index);
            if index == chosen && self.has_keyboard() {
                row.bar(MARGIN - 32, 8, 44, 38);
            }
            rows.push(row);
            y += NOTE_H;
        }
        rows.push(Row::new(y, self.height - FOOT - y, 0));
    }

    fn bar(&self) -> Row {
        let mut row = Row::new(0, TOP, 62);
        let shown = self.vault.as_deref().unwrap_or(LOOSE);
        let title = match &self.view {
            View::Note(note) if !note.bar => return row,
            View::Vaults { .. } => "Vaults".to_string(),
            View::Note(_) => format!("‹ {shown}"),
            View::Notes { .. } | View::Ask { .. } => "‹ Vaults".to_string(),
        };
        // It must not run into "Refresh".
        row.text(MARGIN, Face::Bold, &fit(&title, Face::Bold, self.width / 3));
        row.text((self.width - width(Face::Ui, "Refresh")) / 2, Face::Ui, "Refresh");
        // The middle of the bar, without the line below it
        let up = row.base - (TOP - 2) / 2;
        row.items.push(Item { x: self.width - MARGIN - CROSS_SIZE, ink: Ink::Cross(up) });
        row.bar(0, self.width, 2, 62 - TOP + 2);
        row
    }

    fn footer(&self) -> Row {
        let mut row = Row::new(self.height - FOOT, FOOT, 34);
        let right_end = self.width - MARGIN;
        let (left, right) = match &self.view {
            View::Note(note) => {
                let words = format!("{} {}", note.words, if note.words == 1 { "word" } else { "words" });
                let left = match (&self.message, self.has_keyboard()) {
                    (Some(message), _) => format!("{words} · {message}"),
                    (None, true) => words,
                    (None, false) => format!("{words} · No keyboard"),
                };
                (left, format!("{}.md", note.name))
            }
            view => {
                let per_page = self.notes_per_page();
                let right = match view {
                    View::Vaults { vaults, chosen } => Some((vaults.len(), *chosen)),
                    View::Notes { names, chosen } => Some((names.len(), *chosen)),
                    _ => None,
                }
                .filter(|(last, _)| last / per_page > 0)
                .map_or_else(String::new, |(last, chosen)| {
                    format!("{} / {}", chosen / per_page + 1, last / per_page + 1)
                });
                // Which vault these notes are in
                let right = match (view, &self.vault) {
                    (View::Notes { .. }, Some(vault)) if right.is_empty() => vault.clone(),
                    (View::Notes { .. }, Some(vault)) => format!("{vault} · {right}"),
                    _ => right,
                };
                let left = if let Some(message) = &self.message {
                    message.clone()
                } else if self.has_keyboard() {
                    "Keyboard connected".to_string()
                } else if self.pairing.is_some() {
                    "Waiting for the keyboard. Tap here for another one.".to_string()
                } else if self.picker_command.is_some() {
                    "No keyboard. Tap here to find one.".to_string()
                } else {
                    "No keyboard".to_string()
                };
                (left, right)
            }
        };
        let space = right_end - MARGIN - 40;
        let left = fit(&left, Face::Ui, space);
        let used = row.text(MARGIN, Face::Ui, &left);
        let right = fit(&right, Face::Ui, right_end - used - 40);
        row.text(right_end - width(Face::Ui, &right), Face::Ui, &right);
        row
    }
}

impl Note {
    fn edit_title(&mut self, title: String) -> Change {
        self.title = Some(title);
        self.editor.active = false;
        if self.editor.show_title() { Change::Flash } else { Change::Moved }
    }

    fn title_key(&mut self, action: Action) -> Change {
        let Some(title) = &mut self.title else { return Change::None };
        match action {
            Action::Char(c) if title.chars().count() < LONGEST_TITLE => match name_char(c) {
                Some(c) => title.push(c),
                None => return Change::None,
            },
            Action::Backspace => drop(title.pop()),
            Action::DeleteWord => title.clear(),
            _ => return Change::None,
        }
        if self.editor.show_title() {
            Change::Flash
        } else if std::mem::take(&mut self.bar) {
            Change::Shown
        } else {
            Change::Typed
        }
    }

    /// Starts the clock for saving. `before` is `edits` before the change.
    fn edited(&mut self, before: u64, now: i64) -> bool {
        if self.editor.doc.edits == before {
            return false;
        }
        if before == self.saved {
            self.first_unsaved = now;
        }
        self.last_edit = now;
        true
    }

    fn key(&mut self, action: Action, now: i64) -> Change {
        let e = &mut self.editor;
        let before = (e.doc.edits, e.doc.cursor());
        let mut turned = false;
        match action {
            Action::Up => e.vertical(false),
            Action::Down => e.vertical(true),
            Action::PageUp => turned = e.page(false),
            Action::PageDown => turned = e.page(true),
            _ => {
                e.forget_column();
                match action {
                    Action::Char(c) => e.doc.insert(c),
                    Action::Backspace => e.doc.backspace(),
                    Action::DeleteWord => e.doc.delete_word(),
                    Action::Delete => e.doc.delete(),
                    Action::Tab => e.doc.tab(),
                    Action::Untab => e.doc.untab(),
                    Action::Toggle => drop(e.doc.toggle_task(e.doc.cursor().0)),
                    Action::Left(word) => e.doc.left(word),
                    Action::Right(word) => e.doc.right(word),
                    Action::Home(false) => e.line_edge(false),
                    Action::End(false) => e.line_edge(true),
                    Action::Home(true) => e.doc.set_cursor((0, 0)),
                    Action::End(true) => e.doc.set_cursor((usize::MAX, usize::MAX)),
                    _ => return Change::None,
                }
            }
        }
        turned |= e.follow();
        let edited = self.edited(before.0, now);
        if turned {
            Change::Flash
        } else if std::mem::take(&mut self.bar) {
            Change::Shown
        } else if edited {
            Change::Typed
        } else if self.editor.doc.cursor() != before.1 {
            Change::Moved
        } else {
            Change::None
        }
    }
}

/// A password shows as stars.
fn shown_answer(question: &Question, typed: &str, most: i32) -> String {
    let shown = match question {
        Question::Name => typed.to_string(),
        _ => "*".repeat(typed.chars().count()),
    };
    fit(&shown, Face::Body, most)
}

/// Long titles are smaller, so that they stay on one line.
fn title_look(title: &str, most: i32) -> (Face, String) {
    let face = [Face::H1, Face::H2, Face::H3].into_iter().find(|f| width(*f, title) <= most).unwrap_or(Face::Bold);
    (face, fit(title, face, most))
}
