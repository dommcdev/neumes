//! Neumes on the desktop: the shared core (`src/core`, run by QuickJS) behind a
//! native Rune window. `cargo run --release` from `desktop/`, optionally with a
//! `.gabc` or `.ly` path to open.

mod engine;
mod fonts;
mod images;
mod lily;
mod palette;
mod raster;
mod view;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use rune::prefs::Prefs;
use rune::{AppSpec, FileDialogOptions, Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};
use serde_json::json;

use engine::Engine;

const MAX_SIZE: u64 = 4 * 1024 * 1024;
const PAPER_WIDTH: f32 = 612.0;
const DRAFT: &str = "draft";
/// The folder of the last score opened or saved, so file dialogs start there.
const LAST_DIR: &str = "lastDir";
/// The folder whose scores the file bar lists.
const FOLDER: &str = "folder";
const EXTENSIONS: &[&str] = &["gabc", "ly"];

/// For work off the UI thread (LilyPond) to report back.
static APP: OnceLock<rune::AppHandle<State>> = OnceLock::new();

fn is_lily(name: &str) -> bool {
    name.to_lowercase().ends_with(".ly")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    System,
}

/// The open score. Its content lives in the engine.
pub struct Score {
    pub path: Option<PathBuf>,
    pub name: String,
    /// What the file held when it was opened or last saved, to notice other programs' edits.
    pub disk: String,
    /// Restored from a draft and not yet written to any file.
    pub recovered: bool,
    pub header_height: f32,
    pub view: engine::View,
}

impl Score {
    pub fn lily(&self) -> bool {
        self.view.kind == "ly"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Open,
    OpenFolder,
    OpenPath(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Purpose {
    Discard(Then),
    DiskChanged,
    Recover,
    About,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Question { title: String, text: String, choices: Vec<(&'static str, &'static str, Style)>, purpose: Purpose },
    Shortcuts,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Plain,
    Primary,
    Danger,
}

#[derive(Serialize, Deserialize)]
struct Draft {
    name: String,
    source: String,
}

pub struct DragState {
    last: (f32, f32),
    fine: bool,
}

pub struct State {
    pub engine: Engine,
    pub score: Option<Score>,
    pub zoom: f32,
    /// The zoom staff images are drawn at; it follows `zoom` once zooming pauses.
    pub raster_zoom: f32,
    zoom_due: Option<f64>,
    pub theme: Theme,
    pub menu_open: bool,
    pub dialog: Option<Dialog>,
    pub toast: Option<String>,
    toast_due: f64,
    pub drop_hover: bool,
    pub window_width: f32,
    drag: Option<DragState>,
    prefs: Prefs,
    draft_due: Option<f64>,
    pub images: images::Images,
    /// The notes field; the engine holds what is saved.
    pub notes: TextEdit,
    /// Counts LilyPond engravings started, so only the latest one opens.
    engraving: u64,
    /// The open folder and its scores, listed in the file bar.
    pub folder: Option<PathBuf>,
    pub folder_files: Vec<PathBuf>,
}

impl State {
    fn new() -> State {
        let engine = Engine::new().unwrap_or_else(|e| panic!("could not start the score engine: {e}"));
        // Headless runs (snapshots, scripts) never touch the real theme or draft.
        let headless = std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--script" | "--tree" | "--frames" | "--video" | "--strip"));
        let prefs = if headless { Prefs::memory() } else { Prefs::open("net.dommcdev.neumes") };
        let theme = prefs.get("theme").unwrap_or(Theme::System);
        let mut s = State {
            engine, score: None, zoom: 1.5, raster_zoom: 1.5, zoom_due: None, theme, menu_open: false,
            dialog: None, toast: None, toast_due: 0.0, drop_hover: false, window_width: 1100.0, drag: None,
            prefs, draft_due: None, images: images::Images::default(), notes: TextEdit::new(""), engraving: 0,
            folder: None, folder_files: Vec::new(),
        };
        if let Some(folder) = s.prefs.get::<PathBuf>(FOLDER).filter(|f| f.is_dir()) { s.set_folder(folder); }
        if s.prefs.contains(DRAFT) {
            s.dialog = Some(question("Recover unsaved chords?",
                "A local draft from your previous session is available. Recover it, then use Save as to write it to a file.",
                vec![("discard", "Discard draft", Style::Plain), ("restore", "Recover", Style::Primary)], Purpose::Recover));
        }
        s
    }

    pub fn unsaved(&self) -> bool {
        self.score.as_ref().is_some_and(|s| s.view.dirty || s.recovered)
    }

    pub fn dark(&self, system_dark: bool) -> bool {
        self.theme == Theme::Dark || (self.theme == Theme::System && system_dark)
    }

    fn toast(&mut self, tx: &mut Tx, message: impl Into<String>) {
        self.toast = Some(message.into());
        self.toast_due = tx.clock() + 6.0;
        tx.wake_after(Duration::from_secs(6));
    }

    /// Reads the engine's state after an edit and schedules the draft.
    fn refresh(&mut self, tx: &mut Tx) {
        let Some(score) = self.score.as_mut() else { return };
        match self.engine.view() {
            Ok(view) => score.view = view,
            Err(e) => eprintln!("neumes: {e}"),
        }
        let title = format!("{}{} — Neumes", if self.unsaved() { "• " } else { "" }, self.score.as_ref().unwrap().name);
        tx.set_title(&title);
        self.draft_due = Some(tx.clock() + 0.3);
        tx.wake_after(Duration::from_millis(300));
    }

    fn write_draft(&mut self) {
        self.draft_due = None;
        let result = match (&self.score, self.unsaved()) {
            // Not "serialize", which would end the chord being typed between keystrokes.
            (Some(score), true) => match self.engine.call::<String>("draft", json!([])) {
                Ok(source) => self.prefs.set(DRAFT, &Draft { name: score.name.clone(), source }),
                Err(_) => Ok(()),
            },
            _ => if self.prefs.contains(DRAFT) { self.prefs.remove(DRAFT) } else { Ok(()) },
        };
        if let Err(e) = result { eprintln!("neumes: could not keep a draft: {e}"); }
    }

    fn set_zoom(&mut self, tx: &mut Tx, zoom: f32) {
        self.zoom = zoom.clamp(0.3, 5.0);
        self.zoom_due = Some(tx.clock() + 0.12);
        tx.wake_after(Duration::from_millis(130));
    }

    /// Opens `source` in place of the current score, keeping the current one when it fails.
    /// A `recovered` draft is not yet written to any file.
    fn load(&mut self, tx: &mut Tx, source: String, name: String, path: Option<PathBuf>, recovered: bool) {
        if is_lily(&name) {
            return self.engrave(tx, source, name, path, recovered);
        }
        if !name.to_lowercase().ends_with(".gabc") {
            return self.toast(tx, "Please open a .gabc chant or .ly LilyPond file.");
        }
        self.engraving += 1;
        let opened = self.engine.open(&source);
        self.opened(tx, opened, source, name, path, recovered);
    }

    /// LilyPond engraves the score (without its chords) once, off the UI thread.
    fn engrave(&mut self, tx: &mut Tx, source: String, name: String, path: Option<PathBuf>, recovered: bool) {
        let (music, settings) = match self.engine.lily_music(&source).and_then(|m| Ok((m, self.engine.lily_settings()?))) {
            Ok(found) => found,
            Err(e) => return self.toast(tx, format!("Could not open score: {e}")),
        };
        self.engraving += 1;
        let id = self.engraving;
        self.toast(tx, format!("Engraving {name} with LilyPond…"));
        let include = path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        let work = move || {
            let engraved = lily::engrave(&music, include.as_deref().filter(|d| !d.as_os_str().is_empty()), &settings, &name);
            if let Some(app) = APP.get() {
                app.update(move |s: &mut State, tx| {
                    if s.engraving != id { return; }
                    let opened = engraved.and_then(|e| s.engine.open_lily(&source, &name, &e));
                    s.opened(tx, opened, source, name, path, recovered);
                });
            }
        };
        if let Err(e) = rune::task::spawn("lilypond", work) { self.toast(tx, format!("Could not open score: {e}")); }
    }

    fn opened(&mut self, tx: &mut Tx, opened: Result<engine::Opened, String>, source: String, name: String, path: Option<PathBuf>, recovered: bool) {
        let opened = opened.and_then(|o| self.engine.view().map(|v| (o, v)));
        match opened {
            Ok((opened, view)) => {
                self.images.reset();
                self.toast = None;
                let disk = if recovered { String::new() } else { source };
                self.notes = TextEdit::new(view.notes.clone());
                self.score = Some(Score { path, name, disk, recovered, header_height: opened.header_height, view });
                self.images.header_svg = opened.header;
                let width = self.score.as_ref().map_or(PAPER_WIDTH, |s| if s.lily() { s.view.width } else { PAPER_WIDTH });
                let fit = (self.window_width - if self.window_width < 650.0 { 24.0 } else { 80.0 }) / width;
                self.zoom = fit.min(1.6).clamp(0.3, 5.0);
                self.raster_zoom = self.zoom;
                tx.scroll_to_instant("workspace", 0.0, 0.0);
                self.refresh(tx);
            }
            Err(e) => self.toast(tx, format!("Could not open score: {e}")),
        }
    }

    fn load_path(&mut self, tx: &mut Tx, path: PathBuf) {
        self.remember_dir(path.parent());
        let name = file_name(&path);
        match read_score(&path) {
            Ok(source) => self.load(tx, source, name, Some(path), false),
            Err(e) => self.toast(tx, format!("Could not open score: {e}")),
        }
    }

    /// Asks before replacing unsaved changes, then does `then`.
    fn replace(&mut self, tx: &mut Tx, then: Then) {
        if self.unsaved() {
            self.dialog = Some(question("Replace this score?",
                "Opening another file will overwrite your unsaved changes. Save your chords first, or discard them to continue.",
                vec![("cancel", "Cancel", Style::Plain), ("discard", "Discard changes", Style::Danger), ("save", "Save first", Style::Primary)],
                Purpose::Discard(then)));
        } else {
            self.proceed(tx, then);
        }
    }

    fn proceed(&mut self, tx: &mut Tx, then: Then) {
        match then {
            Then::OpenPath(path) => self.load_path(tx, path),
            Then::OpenFolder => {
                let options = FileDialogOptions { title: "Open a folder of scores".into(), directory: self.last_dir(), ..Default::default() };
                tx.open_folder(options, |s: &mut State, result, tx| match result {
                    Ok(Some(folder)) => {
                        s.remember_dir(Some(&folder));
                        s.set_folder(folder);
                        if s.folder_files.is_empty() { s.toast(tx, "No .gabc or .ly files in that folder."); }
                    }
                    Ok(None) => {}
                    Err(e) => s.toast(tx, e.to_string()),
                });
            }
            Then::Open => {
                let options = FileDialogOptions { title: "Open a score".into(), directory: self.last_dir(), ..Default::default() }
                    .filter("Scores", EXTENSIONS)
                    .filter("Gregorian chant", &["gabc"])
                    .filter("LilyPond", &["ly"]);
                tx.open_file(options, |s: &mut State, result, tx| match result {
                    Ok(Some(path)) => s.load_path(tx, path),
                    Ok(None) => {}
                    Err(e) => s.toast(tx, e.to_string()),
                });
            }
        }
    }

    /// Saves to the score's file (or asks where), then does `after`.
    fn save(&mut self, tx: &mut Tx, save_as: bool, after: Option<Then>) {
        let Some(score) = &self.score else { return };
        // Serializing validates every chord before asking for a file.
        let source = match self.engine.serialize() {
            Ok(source) => source,
            Err(e) => return self.toast(tx, format!("Could not save: {e}")),
        };
        match (&score.path, save_as) {
            (Some(path), false) => {
                let path = path.clone();
                match std::fs::read_to_string(&path) {
                    Ok(on_disk) if on_disk != score.disk => {
                        self.dialog = Some(question("The file changed on disk",
                            "Another program may have edited this score. Reload it to keep those edits, or save your work to a different file.",
                            vec![("cancel", "Cancel", Style::Plain), ("reload", "Reload", Style::Plain), ("copy", "Save a copy", Style::Primary)],
                            Purpose::DiskChanged));
                    }
                    // A missing file is simply written again.
                    _ => self.write(tx, path, source, after),
                }
            }
            _ => {
                let (kind, extension) = if score.lily() { ("LilyPond", "ly") } else { ("Gregorian chant", "gabc") };
                let options = FileDialogOptions { title: "Save score".into(), directory: self.last_dir(), file_name: Some(score.name.clone()), ..Default::default() }
                    .filter(kind, &[extension]);
                tx.save_file(options, move |s: &mut State, result, tx| match result {
                    Ok(Some(path)) => s.write(tx, with_extension(path, extension), source.clone(), after.clone()),
                    Ok(None) => {}
                    Err(e) => s.toast(tx, format!("Could not save: {e}")),
                });
            }
        }
    }

    fn write(&mut self, tx: &mut Tx, path: PathBuf, source: String, after: Option<Then>) {
        if let Err(e) = write_atomic(&path, source.as_bytes()) {
            return self.toast(tx, format!("Could not save: {e}"));
        }
        if let Err(e) = self.engine.run("saved", json!([source])) {
            return self.toast(tx, format!("Could not save: {e}"));
        }
        self.remember_dir(path.parent());
        if self.folder.as_deref() == path.parent() { self.list_folder(); }
        if let Some(score) = self.score.as_mut() {
            score.name = file_name(&path);
            score.path = Some(path);
            score.disk = source;
            score.recovered = false;
        }
        self.refresh(tx);
        self.write_draft();
        if let Some(then) = after { self.proceed(tx, then); }
    }

    fn export_pdf(&mut self, tx: &mut Tx) {
        let Some(score) = &self.score else { return };
        if score.lily() { return self.export_lily(tx); }
        let pages = match self.engine.pages(&score.name) {
            Ok(pages) => pages,
            Err(e) => return self.toast(tx, format!("Could not export: {e}")),
        };
        let name = format!("{}.pdf", score.name.strip_suffix(".gabc").unwrap_or(&score.name));
        self.refresh(tx);
        let options = FileDialogOptions { title: "Export to PDF".into(), directory: self.last_dir(), file_name: Some(name), ..Default::default() }.filter("PDF", &["pdf"]);
        tx.save_file(options, move |s: &mut State, result, tx| match result {
            Ok(Some(path)) => {
                let written = raster::pdf(&pages).and_then(|pdf| write_atomic(&with_extension(path, "pdf"), &pdf).map_err(|e| e.to_string()));
                if let Err(e) = written { s.toast(tx, format!("Could not export: {e}")); }
            }
            Ok(None) => {}
            Err(e) => s.toast(tx, format!("Could not export: {e}")),
        });
    }

    /// LilyPond prints the score, with its chords, off the UI thread.
    fn export_lily(&mut self, tx: &mut Tx) {
        let Some(score) = &self.score else { return };
        let source = match self.engine.serialize() {
            Ok(source) => source,
            Err(e) => return self.toast(tx, format!("Could not export: {e}")),
        };
        let include = score.path.as_ref().and_then(|p| p.parent()).filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf);
        let source_name = score.name.clone();
        let name = format!("{}.pdf", score.name.strip_suffix(".ly").unwrap_or(&score.name));
        self.refresh(tx);
        let options = FileDialogOptions { title: "Export to PDF".into(), directory: self.last_dir(), file_name: Some(name), ..Default::default() }.filter("PDF", &["pdf"]);
        tx.save_file(options, move |s: &mut State, result, tx| match result {
            Ok(Some(path)) => {
                s.toast(tx, "Printing with LilyPond…");
                let (source, include, source_name) = (source.clone(), include.clone(), source_name.clone());
                let work = move || {
                    let written = lily::pdf(&source, include.as_deref(), &source_name)
                        .and_then(|pdf| write_atomic(&with_extension(path, "pdf"), &pdf).map_err(|e| e.to_string()));
                    if let Some(app) = APP.get() {
                        app.update(move |s: &mut State, tx| match written {
                            Ok(()) => s.toast(tx, "Exported to PDF."),
                            Err(e) => s.toast(tx, format!("Could not export: {e}")),
                        });
                    }
                };
                if let Err(e) = rune::task::spawn("lilypond", work) { s.toast(tx, format!("Could not export: {e}")); }
            }
            Ok(None) => {}
            Err(e) => s.toast(tx, format!("Could not export: {e}")),
        });
    }

    pub fn action(&mut self, tx: &mut Tx, name: &str) {
        self.menu_open = false;
        match name {
            "open" => self.replace(tx, Then::Open),
            // Picking a folder replaces nothing, so it never asks about unsaved changes.
            "open-folder" => self.proceed(tx, Then::OpenFolder),
            "close-folder" => self.close_folder(),
            "save" => self.save(tx, false, None),
            "save-as" => self.save(tx, true, None),
            "export-pdf" => self.export_pdf(tx),
            "shortcuts" => self.dialog = Some(Dialog::Shortcuts),
            "about" => self.dialog = Some(question("About Neumes",
                "Neumes is for adding accompaniment to Gregorian chant and LilyPond scores. Open a .gabc or .ly file, add chords above the notes, and save your score or export it to PDF. LilyPond scores need LilyPond installed.",
                vec![("close", "Close", Style::Plain)], Purpose::About)),
            "zoom-in" if self.score.is_some() => self.set_zoom(tx, self.zoom * 1.15),
            "zoom-out" if self.score.is_some() => self.set_zoom(tx, self.zoom / 1.15),
            "undo" | "redo" if self.score.is_some() => {
                let _ = self.engine.run(name, json!([]));
                self.refresh(tx);
            }
            _ => {}
        }
    }

    /// Where file dialogs start: the last folder used, if it's still there.
    fn last_dir(&self) -> Option<PathBuf> {
        self.prefs.get::<PathBuf>(LAST_DIR).filter(|d| d.is_dir())
    }

    fn remember_dir(&mut self, dir: Option<&Path>) {
        let Some(dir) = dir.filter(|d| !d.as_os_str().is_empty()) else { return };
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if self.prefs.get::<PathBuf>(LAST_DIR).as_ref() != Some(&dir) {
            if let Err(e) = self.prefs.set(LAST_DIR, &dir) { eprintln!("neumes: {e}"); }
        }
    }

    fn set_folder(&mut self, folder: PathBuf) {
        if self.prefs.get::<PathBuf>(FOLDER).as_ref() != Some(&folder) {
            if let Err(e) = self.prefs.set(FOLDER, &folder) { eprintln!("neumes: {e}"); }
        }
        self.folder = Some(folder);
        self.list_folder();
    }

    /// Reads the open folder's scores, sorted by name.
    fn list_folder(&mut self) {
        let Some(folder) = &self.folder else { return };
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten()
            .map(|entry| entry.path())
            .filter(|path| is_score(path) && path.is_file())
            .collect();
        files.sort_by_cached_key(|path| natural_key(&file_name(path)));
        self.folder_files = files;
    }

    fn close_folder(&mut self) {
        self.folder = None;
        self.folder_files.clear();
        if let Err(e) = self.prefs.remove(FOLDER) { eprintln!("neumes: {e}"); }
    }

    /// A click in the file bar opens that score, asking first about unsaved changes.
    pub fn open_listed(&mut self, tx: &mut Tx, path: PathBuf) {
        if self.score.as_ref().and_then(|s| s.path.as_ref()) == Some(&path) { return; }
        self.replace(tx, Then::OpenPath(path));
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        if let Err(e) = self.prefs.set("theme", &theme) { eprintln!("neumes: {e}"); }
    }

    pub fn answer(&mut self, tx: &mut Tx, choice: &str) {
        let Some(Dialog::Question { purpose, .. }) = self.dialog.take() else {
            self.dialog = None;
            return;
        };
        match (purpose, choice) {
            (Purpose::Discard(then), "discard") => self.proceed(tx, then),
            (Purpose::Discard(then), "save") => self.save(tx, false, Some(then)),
            (Purpose::DiskChanged, "reload") => {
                if let Some(path) = self.score.as_ref().and_then(|s| s.path.clone()) { self.load_path(tx, path); }
            }
            (Purpose::DiskChanged, "copy") => self.save(tx, true, None),
            (Purpose::Recover, "restore") => {
                let draft: Option<Draft> = self.prefs.get(DRAFT);
                // Not yet written to any file: keep the draft until a save, and say it's unsaved.
                if let Some(draft) = draft { self.load(tx, draft.source, draft.name, None, true); }
            }
            (Purpose::Recover, "discard") => { let _ = self.prefs.remove(DRAFT); }
            _ => {}
        }
    }

    /// After the notes field changes.
    pub fn notes_changed(&mut self, tx: &mut Tx) {
        if self.score.is_none() { return; }
        if let Err(e) = self.engine.run("setNotes", json!([self.notes.text])) { eprintln!("neumes: {e}"); }
        self.refresh(tx);
    }

    // Pointer input on a staff, in staff points from the top of its image.
    pub fn press(&mut self, tx: &mut Tx, staff: usize, x: f32, y: f32, clicks: u32, fine: bool) {
        self.menu_open = false;
        // Chord keys go to the score again, not the notes.
        tx.blur();
        if self.score.is_none() { return; }
        let result = if clicks >= 2 {
            self.engine.run("editAt", json!([staff, x, y]))
        } else {
            self.engine.run("pointerDown", json!([staff, x, y]))
        };
        if let Err(e) = result { eprintln!("neumes: {e}"); }
        self.drag = Some(DragState { last: (0.0, 0.0), fine });
        self.refresh(tx);
    }

    pub fn drag_to(&mut self, tx: &mut Tx, staff: usize, x: f32, travel: (f32, f32)) {
        let Some(drag) = self.drag.as_mut() else { return };
        let (dx, dy) = ((travel.0 - drag.last.0) / self.zoom, (drag.last.1 - travel.1) / self.zoom);
        let distance = travel.0.hypot(travel.1);
        let moved = self.engine.call::<bool>("pointerMove", json!([staff, x, dx, dy, drag.fine, distance])).unwrap_or(false);
        if moved || distance > 3.0 { drag.last = travel; }
        if moved { self.refresh(tx); }
    }

    /// The staff under a point given relative to staff `from`, and the x there.
    pub fn staff_at(&self, from: usize, x: f32, y: f32) -> (usize, f32) {
        let Some(score) = &self.score else { return (from, x) };
        let staves = &score.view.staves;
        let (mut index, mut y) = (from, y);
        while y < 0.0 && index > 0 {
            index -= 1;
            y += staves[index].height + staves[index].gap;
        }
        while index + 1 < staves.len() && y > staves[index].height + staves[index].gap {
            y -= staves[index].height + staves[index].gap;
            index += 1;
        }
        (index, x)
    }

    pub fn release(&mut self) {
        self.drag = None;
        let _ = self.engine.run("pointerUp", json!([]));
    }

    pub fn drop_files(&mut self, tx: &mut Tx, files: &[PathBuf]) {
        self.drop_hover = false;
        if let Some(path) = files.first() { self.replace(tx, Then::OpenPath(path.clone())); }
    }

    pub fn magnify(&mut self, tx: &mut Tx, delta: f32) {
        if self.score.is_some() { self.set_zoom(tx, self.zoom * (1.0 + delta)); }
    }
}

pub fn question(title: &str, text: &str, choices: Vec<(&'static str, &'static str, Style)>, purpose: Purpose) -> Dialog {
    Dialog::Question { title: title.into(), text: text.into(), choices, purpose }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| "chant.gabc".into(), |n| n.to_string_lossy().into_owned())
}

/// Sorts names as people read them: "2" before "10", ignoring case.
fn natural_key(name: &str) -> Vec<(u8, u128, String)> {
    let mut key = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut part = String::new();
        while let Some(&c) = chars.peek().filter(|c| c.is_ascii_digit() == digit) { part.push(c); chars.next(); }
        key.push(if digit { (0, part.parse().unwrap_or(u128::MAX), part) } else { (1, 0, part.to_lowercase()) });
    }
    key
}

fn is_score(path: &Path) -> bool {
    path.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    let has = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if has { path } else { let mut p = path.into_os_string(); p.push("."); p.push(extension); p.into() }
}

fn read_score(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_SIZE { return Err("Scores must be smaller than 4 MiB.".into()); }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Writes beside the target and renames over it, so a failed write never leaves half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temp = dir.join(format!(".{}.{}.tmp", file_name(path), std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(meta) = std::fs::metadata(path) { let _ = std::fs::set_permissions(&temp, meta.permissions()); }
        std::fs::rename(&temp, path)
    })();
    if result.is_err() { let _ = std::fs::remove_file(&temp); }
    result
}

/// The browser's name for a key (`KeyboardEvent.key`), as the shared key bindings expect.
fn dom_key(event: &KeyEvent) -> Option<String> {
    Some(match &event.key {
        Key::Text(text) => text.clone(),
        Key::Command(c) => c.to_string(),
        Key::Enter => "Enter".into(),
        Key::Backspace => "Backspace".into(),
        Key::Delete => "Delete".into(),
        Key::Left => "ArrowLeft".into(),
        Key::Right => "ArrowRight".into(),
        Key::Up => "ArrowUp".into(),
        Key::Down => "ArrowDown".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "PageUp".into(),
        Key::PageDown => "PageDown".into(),
        Key::Escape => "Escape".into(),
        Key::Tab => "Tab".into(),
        Key::Function(n) => format!("F{n}"),
        _ => return None,
    })
}

fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(key) = dom_key(event) else { return false };
    let m = event.mods;
    let (ctrl, shift, alt) = (m.cmd || m.ctrl, m.shift, m.alt);
    if let Some(dialog) = &s.dialog {
        if key == "Escape" {
            match dialog {
                Dialog::Question { .. } => s.answer(tx, "cancel"),
                Dialog::Shortcuts => s.dialog = None,
            }
            return true;
        }
        return false;
    }
    if key == "Escape" && s.menu_open {
        s.menu_open = false;
        return true;
    }
    if ctrl {
        let action = match key.to_lowercase().as_str() {
            "o" => Some(if shift { "open-folder" } else { "open" }),
            "s" => Some(if shift { "save-as" } else { "save" }),
            "+" | "=" => Some("zoom-in"),
            "-" | "_" => Some("zoom-out"),
            _ => None,
        };
        if let Some(action) = action {
            s.action(tx, action);
            return true;
        }
    }
    if key == "F1" {
        s.dialog = Some(Dialog::Shortcuts);
        return true;
    }
    if s.score.is_none() || s.menu_open { return false; }
    // Keys the notes field passed on: Escape leaves it, the rest are not chords.
    if tx.focused() == Some("notes") {
        if key == "Escape" { tx.blur(); return true; }
        return false;
    }
    if !alt && (key == "PageUp" || key == "PageDown") {
        tx.scroll_page("workspace", if key == "PageUp" { -1 } else { 1 });
        return true;
    }
    // Typed text arrives as one string; the editor takes it a character at a time.
    let keys: Vec<String> = if matches!(event.key, Key::Text(_)) { key.chars().map(String::from).collect() } else { vec![key] };
    let mut handled = false;
    let mut reveal = false;
    for key in keys {
        match s.engine.key(&key, ctrl, shift, alt) {
            Ok(r) => { handled |= r.handled; reveal |= r.reveal; }
            Err(e) => eprintln!("neumes: {e}"),
        }
    }
    if handled {
        s.refresh(tx);
        if reveal && let Some(score) = &s.score {
            // A LilyPond page is taller than the window: reveal the note, not the page.
            if score.lily() { tx.scroll_into_view("note-cursor"); }
            else { tx.scroll_into_view(format!("staff-{}", score.view.cursor.staff)); }
        }
    }
    handled
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.toast.is_some() && now >= s.toast_due {
        s.toast = None;
        changed = true;
    }
    if let Some(due) = s.zoom_due {
        if now >= due {
            s.zoom_due = None;
            s.raster_zoom = s.zoom;
            changed = true;
        } else {
            tx.wake_after(Duration::from_secs_f64(due - now));
        }
    }
    if let Some(due) = s.draft_due {
        if now >= due { s.write_draft(); } else { tx.wake_after(Duration::from_secs_f64(due - now)); }
    }
    changed
}

fn init() -> State {
    State::new()
}

fn main() {
    if std::env::args().skip(1).any(|a| a == "--version" || a == "-V") {
        println!("neumes {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let spec = AppSpec {
        min_size: Some((420.0, 400.0)),
        fonts: &[
            include_bytes!("../assets/Inter-Regular.ttf"),
            include_bytes!("../assets/Inter-Medium.ttf"),
            include_bytes!("../assets/Inter-SemiBold.ttf"),
            fonts::PAGELLA[0], fonts::PAGELLA[1], fonts::PAGELLA[2], fonts::PAGELLA[3],
        ],
        families: ("Inter", "Inter"),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Neumes", (1100.0, 860.0), init, view::view)
    };
    // Matches desktop/linux/net.dommcdev.neumes.desktop, so the window gets its icon.
    rune::set_app_id("net.dommcdev.neumes");
    let path = std::env::args_os().skip(1).map(PathBuf::from).find(|p| is_score(p));
    let app = rune::App::new(spec).on_close(|s: &mut State, _| s.write_draft());
    let _ = APP.set(app.handle());
    if let Some(path) = path {
        app.handle().update(move |s: &mut State, tx| s.load_path(tx, path));
    }
    app.run();
}

