use std::path::Path;

use similar::TextDiff;

/// Files past this are compared by the replaced text alone.
const MAX_FILE: u64 = 2 * 1024 * 1024;

fn unified(old: &str, new: &str) -> String {
    TextDiff::from_lines(old, new).unified_diff().context_radius(3).to_string()
}

fn read(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    (size <= MAX_FILE).then(|| std::fs::read_to_string(path).ok()).flatten()
}

/// What an edit would change, shown with the lines around it.
pub fn edit(path: &Path, old: &str, new: &str, all: bool) -> String {
    match read(path) {
        Some(before) if !old.is_empty() && before.contains(old) => {
            let after = if all { before.replace(old, new) } else { before.replacen(old, new, 1) };
            unified(&before, &after)
        }
        _ => unified(old, new),
    }
}

/// What writing the whole file would change. A file too large or not text says so: the user must
/// not take a replaced file for a new one.
pub fn write(path: &Path, content: &str) -> String {
    match read(path) {
        Some(before) => unified(&before, content),
        None if path.exists() => {
            format!("@@ replaces the whole existing file @@\n{}", prefixed('+', content))
        }
        None => unified("", content),
    }
}

/// Every line of a file added or removed whole.
pub fn prefixed(sign: char, content: &str) -> String {
    content.lines().map(|line| format!("{sign}{line}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_shows_the_lines_around_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();

        let diff = edit(&path, "two", "TWO", false);

        assert!(diff.contains(" one\n-two\n+TWO\n three"), "{diff}");
    }

    #[test]
    fn overwriting_a_file_that_is_not_text_does_not_look_like_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();

        assert!(write(&path, "x").starts_with("@@ replaces the whole existing file"));
    }
}
