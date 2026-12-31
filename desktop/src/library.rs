//! Paths in the library are relative to the folder picked by the user.
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nucleo_matcher::{
    chars::normalize,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
    Config, Matcher, Utf32Str,
};
use rune::{Key, KeyEvent, Tx};

use crate::{file_name, is_score, natural_key, Dialog, State, APP};

type Groups = BTreeMap<PathBuf, Vec<PathBuf>>;

#[derive(Default)]
pub struct Library {
    pub groups: Groups,
    pub selected: PathBuf,
    // Dropping the UI's handle cancels a walk, even when reopening the same root.
    scan: Option<Arc<()>>,
    pub matches: Vec<PathBuf>,
    pub cursor: usize,
}

fn scan(root: &Path, cancelled: impl Fn() -> bool) -> Option<Groups> {
    let mut pending = vec![PathBuf::new()];
    let mut groups = Groups::new();
    while let Some(dir) = pending.pop() {
        if cancelled() {
            return None;
        }
        let Ok(entries) = std::fs::read_dir(root.join(&dir)) else {
            continue;
        };
        let mut scores = Vec::new();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(dir.join(entry.file_name()));
            } else if is_score(Path::new(&entry.file_name()))
                && (kind.is_file() || entry.path().is_file())
            {
                scores.push(dir.join(entry.file_name()));
            }
        }
        if !scores.is_empty() {
            scores.sort_by_cached_key(|path| natural_key(&file_name(path)));
            groups.insert(dir, scores);
        }
    }
    Some(groups)
}

impl Library {
    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn saved(&mut self, relative: &Path) {
        if !is_score(relative) {
            return;
        }
        let Some(dir) = relative.parent() else { return };
        let files = self.groups.entry(dir.to_owned()).or_default();
        if !files.iter().any(|p| p == relative) {
            files.push(relative.to_owned());
            files.sort_by_cached_key(|p| natural_key(&file_name(p)));
        }
    }

    pub fn search(&mut self, query: &str) {
        let query = words(query);
        let paths = || self.groups.values().flatten();
        let mut hits: Vec<_> = paths()
            .filter_map(|path| Some((literal_rank(&query, path)?, path)))
            .collect();
        // Scattered letters match nearly any path, so only fall back to them.
        if hits.is_empty() {
            let pattern = Pattern::new(
                &query,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            );
            let mut matcher = Matcher::new(Config::DEFAULT);
            let mut buf = Vec::new();
            hits = paths()
                .filter_map(|path| {
                    let text = words(&path.to_string_lossy());
                    let score = pattern.score(Utf32Str::new(&text, &mut buf), &mut matcher)?;
                    Some(((0, Reverse(score as usize), text.len()), path))
                })
                .collect();
        }
        hits.sort_by_key(|hit| hit.0);
        self.matches = hits.into_iter().map(|(_, path)| path.clone()).collect();
        self.cursor = 0;
    }
}

/// Lowercase, unaccented words separated by single spaces.
fn words(text: &str) -> String {
    let text: String = text
        .chars()
        .map(normalize)
        .flat_map(char::to_lowercase)
        .collect();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Ranks a path containing every query word, best first: the phrase starting
/// the name, the phrase later in the name, words starting words of the name,
/// then of the path, then anywhere. Ties prefer more words in the name, then
/// shorter names.
fn literal_rank(query: &str, path: &Path) -> Option<(u8, Reverse<usize>, usize)> {
    if query.is_empty() {
        return Some((0, Reverse(0), 0));
    }
    // The leading space lets " word" match only at the start of a word.
    let name = format!(" {}", words(&file_name(path)));
    let full = format!(" {}", words(&path.to_string_lossy()));
    let starts = |text: &str, word: &str| text.contains(&format!(" {word}"));
    let total = query.split(' ').count();
    let in_name = query.split(' ').filter(|w| starts(&name, w)).count();
    let tier = if name[1..].starts_with(query) {
        0
    } else if starts(&name, query) {
        1
    } else if in_name == total {
        2
    } else if query.split(' ').all(|w| starts(&full, w)) {
        3
    } else if query.split(' ').all(|w| full.contains(w)) {
        4
    } else {
        return None;
    };
    Some((tier, Reverse(in_name), name.len()))
}

impl State {
    pub fn scan_folder(&mut self, tx: &mut Tx, root: PathBuf) {
        let token = Arc::new(());
        let id = Arc::downgrade(&token);
        self.folder = Some(root.clone());
        self.library = Library {
            scan: Some(token),
            ..Library::default()
        };
        tx.scroll_to_instant("folder-scroll", 0.0, 0.0);
        let work = move || {
            let Some(groups) = scan(&root, || id.strong_count() == 0) else {
                return;
            };
            if let Some(app) = APP.get() {
                app.update(move |s: &mut State, _| {
                    if id.upgrade().is_none() {
                        return;
                    }
                    s.library.scan = None;
                    // A Save As may have landed in an already scanned directory.
                    let saved = std::mem::replace(&mut s.library.groups, groups);
                    for path in saved.values().flatten() {
                        s.library.saved(path);
                    }
                    if s.dialog == Some(Dialog::Search) {
                        s.library.search(&s.query.text);
                    }
                });
            }
        };
        if let Err(e) = rune::task::spawn("scores", work) {
            self.library.scan = None;
            self.toast(tx, format!("Could not scan folder: {e}"));
        }
    }

    pub fn select_group(&mut self, tx: &mut Tx, dir: &Path) {
        self.library.selected = dir.to_owned();
        tx.scroll_to_instant("folder-scroll", 0.0, 0.0);
    }

    pub fn choose_match(&mut self, tx: &mut Tx, index: usize) {
        let Some(path) = self.library.matches.get(index).cloned() else {
            return;
        };
        let Some(root) = &self.folder else { return };
        let full = root.join(&path);
        self.dialog = None;
        tx.blur();
        self.select_group(tx, path.parent().unwrap());
        self.open_listed(tx, full);
    }

    pub fn search_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let lib = &mut self.library;
        match event.key {
            Key::Up => lib.cursor = lib.cursor.saturating_sub(1),
            Key::Down => lib.cursor = (lib.cursor + 1).min(lib.matches.len().saturating_sub(1)),
            Key::Enter => self.choose_match(tx, self.library.cursor),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods, Runtime};
    use std::fs;

    #[test]
    fn search_ranks_names_before_scattered_letters() {
        let mut lib = Library::default();
        for path in [
            "chant/scores/holy-family/of--tulerunt_jesum.gabc",
            "chant/scores/holy-family/al--vere_tu_es.gabc",
            "hymns/scores/o_holy_night.ly",
            "hymns/scores/o_holy_name.ly",
            "hymns/scores/o_salutaris_hostia.ly",
        ] {
            lib.saved(Path::new(path));
        }
        let mut find = |query: &str| {
            lib.search(query);
            lib.matches.iter().map(|p| file_name(p)).collect::<Vec<_>>()
        };
        let holy = find("o holy");
        assert_eq!(holy[..2], ["o_holy_name.ly", "o_holy_night.ly"]);
        assert!(!holy.contains(&"o_salutaris_hostia.ly".into()));
        assert_eq!(find("night holy"), ["o_holy_night.ly"]);
        assert_eq!(find("Ó_Holy ni"), ["o_holy_night.ly"]);
        assert_eq!(find("family vere"), ["al--vere_tu_es.gabc"]);
        assert_eq!(find("slutrs")[0], "o_salutaris_hostia.ly");
        assert_eq!(find("").len(), 5);
        assert!(find("zzz").is_empty());
    }

    #[test]
    fn browse_and_find_nested_scores() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("dev/chant/kyriale");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("hymn.LY"), "").unwrap();
        fs::write(root.join("dev/notes.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root, dir.join("loop")).unwrap();
        for name in ["10.gabc", "2.gabc"] {
            fs::write(dir.join(name), "name: Test;\n%%\n(c4) A(g)men(h.) (::)\n").unwrap();
        }
        let mut state = State::new();
        state.folder = Some(root.to_owned());
        state.library.groups = scan(root, || false).unwrap();
        assert_eq!(state.library.groups.len(), 2);
        assert_eq!(
            state.library.groups[Path::new("dev/chant/kyriale")][0],
            Path::new("dev/chant/kyriale/2.gabc")
        );

        let mut rt = Runtime::new(
            state,
            crate::view::view,
            (800.0, 600.0),
            Env::new(false, 1.0),
        );
        rt.on_key = Some(crate::on_key);
        rt.frame(0.0);
        assert!(rt.find("folder-file-hymn.LY").is_some());
        assert!(rt.find("dir-dev/chant/kyriale").is_some());
        assert!(rt.find("dir-dev").is_none());
        let mut press = |key, mods| {
            rt.key(KeyEvent { key, mods });
            rt.frame(0.016);
        };
        press(
            Key::Command('k'),
            Mods {
                cmd: true,
                ..Default::default()
            },
        );
        press(Key::Text("krl".into()), Mods::default());
        press(Key::Down, Mods::default());
        // The dialog is centered, so its input moves if the panel resizes.
        let input = rt.find("score-query");
        assert!(input.is_some());
        for query in ["", "zzz", "krl"] {
            rt.state.library.search(query);
            rt.frame(0.016);
            assert_eq!(rt.find("score-query"), input);
        }
        rt.state.library.cursor = 1;
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.016);
        assert_eq!(rt.state.query.text, "krl");
        assert_eq!(rt.state.library.matches.len(), 2);
        assert_eq!(
            rt.state.score.as_ref().unwrap().path,
            Some(dir.join("10.gabc"))
        );
        assert!(rt.find("folder-back").is_some());
    }
}
