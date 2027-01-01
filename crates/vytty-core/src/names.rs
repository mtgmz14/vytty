//! File names between a server and this computer.
//!
//! On the server a name is any bytes but "/" and NUL. The window and the
//! calls carry text, so bytes that are not UTF-8 travel as private characters
//! (U+F780 to U+F7FF, one for each byte from 0x80) and come back unchanged.
//!
//! Here a name has to fit the file system: Windows knows characters and names
//! that a server is free to use ("10:30.log" would become an invisible stream
//! of the file "10"), and does not tell "Makefile" from "makefile".
use std::collections::HashSet;

const RAW: u32 = 0xF700;

fn is_raw(c: char) -> bool {
    (RAW + 0x80..=RAW + 0xFF).contains(&(c as u32))
}

/// Bytes from the server as text that [`to_bytes`] turns back into them.
pub fn from_bytes(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    let raw = |out: &mut String, bytes: &[u8]| out.extend(bytes.iter().filter_map(|x| char::from_u32(RAW + *x as u32)));
    for chunk in b.utf8_chunks() {
        for c in chunk.valid().chars() {
            // The private characters themselves: also byte by byte, or they would come back as one.
            if is_raw(c) {
                raw(&mut out, c.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                out.push(c);
            }
        }
        raw(&mut out, chunk.invalid());
    }
    out
}

pub fn to_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if is_raw(c) {
            out.push((c as u32 - RAW) as u8);
        } else {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
    }
    out
}

/// For messages: what cannot be shown as text is a "�", control characters too.
pub fn shown(s: &str) -> String {
    s.chars().map(|c| if is_raw(c) || c.is_control() { '\u{FFFD}' } else { c }).collect()
}

/// What the file system of this computer can do.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub windows: bool,
    /// "A" and "a" are the same file.
    pub case_blind: bool,
}

impl Rules {
    pub const HERE: Rules = Rules { windows: cfg!(windows), case_blind: cfg!(any(windows, target_os = "macos")) };

    /// One folder or file name, never a path: "." and ".." and nothing at all give None.
    pub fn name(&self, name: &str) -> Option<String> {
        if name.is_empty() || name == "." || name == ".." {
            return None;
        }
        let bad = |c: char| c == '/' || c == '\0' || is_raw(c) || (self.windows && (c.is_control() || "<>:\"\\|?*".contains(c)));
        let mut out: String = name.chars().map(|c| if bad(c) { '_' } else { c }).collect();
        if self.windows {
            // Windows drops dots and spaces at the end.
            let keep = out.trim_end_matches(['.', ' ']).len();
            let cut = out[keep..].len();
            out.truncate(keep);
            out.push_str(&"_".repeat(cut));
            let stem = out.split('.').next().unwrap_or("").trim_end().to_uppercase();
            let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)));
            if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
                out.insert(0, '_');
            }
        }
        Some(out)
    }

    /// Two names with the same key are the same file here.
    pub fn key(&self, name: &str) -> String {
        if self.case_blind {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    }
}

/// The names given out in one folder: no two files get the same one.
pub struct Folder {
    rules: Rules,
    taken: HashSet<String>,
}

impl Folder {
    pub fn new(rules: Rules) -> Self {
        Folder { rules, taken: HashSet::new() }
    }

    pub fn name(&mut self, name: &str) -> Option<String> {
        let name = self.rules.name(name)?;
        if self.taken.insert(self.rules.key(&name)) {
            return Some(name);
        }
        let dot = name.rfind('.').filter(|i| *i > 0).unwrap_or(name.len());
        (2..).map(|n| format!("{} ({n}){}", &name[..dot], &name[dot..])).find(|n| self.taken.insert(self.rules.key(n)))
    }
}

/// The last part of a path on the server.
/// "a.tar.gz", 2 -> "a.tar (2).gz": a name next to one that is taken.
pub fn numbered(name: &str, n: usize) -> String {
    match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => format!("{} ({n}){}", &name[..i], &name[i..]),
        None => format!("{name} ({n})"),
    }
}

pub fn base(path: &str) -> &str {
    path.rsplit('/').find(|x| !x.is_empty()).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: Rules = Rules { windows: true, case_blind: true };
    const LINUX: Rules = Rules { windows: false, case_blind: false };

    #[test]
    fn any_bytes_survive() {
        for b in [&b"plain.txt"[..], "zażółć 🚀".as_bytes(), b"za\xbf\xf3\xb3\xe6.txt", b"\xff\xfe", "a\u{F7BF}b".as_bytes(), b"\xef\x9e"] {
            assert_eq!(to_bytes(&from_bytes(b)), b, "{b:?}");
        }
        assert_eq!(from_bytes("zażółć".as_bytes()), "zażółć");
        assert_eq!(shown(&from_bytes(b"a\xbfb\n")), "a\u{FFFD}b\u{FFFD}");
    }

    #[test]
    fn names_fit_the_file_system() {
        let w = |n: &str| WINDOWS.name(n).unwrap();
        assert_eq!(w("report.md"), "report.md");
        assert_eq!(w("dump 2026-12-29 10:30"), "dump 2026-12-29 10_30");
        assert_eq!(w("..\\..\\x"), ".._.._x");
        assert_eq!(w("C:\\x"), "C__x");
        assert_eq!(w("a\tb?*<>|\"c"), "a_b______c");
        assert_eq!(w("end. ."), "end___");
        assert_eq!(w("..."), "___");
        assert_eq!((w("NUL"), w("nul.txt"), w("Com1.log"), w("LPT9 .x"), w("CONIN$")), ("_NUL".into(), "_nul.txt".into(), "_Com1.log".into(), "_LPT9 .x".into(), "_CONIN$".into()));
        assert_eq!((w("console"), w("com"), w("com10")), ("console".into(), "com".into(), "com10".into()));
        assert_eq!(LINUX.name("a:b\\c").unwrap(), "a:b\\c");
        assert_eq!(LINUX.name("a/b").unwrap(), "a_b");
        for r in [WINDOWS, LINUX] {
            assert!(r.name("..").is_none() && r.name(".").is_none() && r.name("").is_none());
        }
    }

    #[test]
    fn no_two_files_get_the_same_name() {
        let mut f = Folder::new(WINDOWS);
        assert_eq!(f.name("Makefile").unwrap(), "Makefile");
        assert_eq!(f.name("makefile").unwrap(), "makefile (2)");
        assert_eq!(f.name("a:b.txt").unwrap(), "a_b.txt");
        assert_eq!(f.name("a?b.txt").unwrap(), "a_b (2).txt");
        assert_eq!(f.name("a*b.txt").unwrap(), "a_b (3).txt");
        assert_eq!(f.name(".profile").unwrap(), ".profile");
        assert_eq!(f.name(".Profile").unwrap(), ".Profile (2)");
        let mut f = Folder::new(LINUX);
        assert_eq!((f.name("Makefile").unwrap(), f.name("makefile").unwrap()), ("Makefile".into(), "makefile".into()));
    }

    #[test]
    fn last_part_of_a_path() {
        assert_eq!((base("/var/log/x.gz"), base("/srv/dir/"), base("/")), ("x.gz", "dir", ""));
    }
}
