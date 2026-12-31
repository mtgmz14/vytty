//! Session logs, one file per device and day: <logDir>/<hostname>#YYYY-MM-DD.log.
//! Every session to the same device that day appends to the same file.
//! The hostname is read from the device prompt ("SW1#", "SW1(config)#",
//! "user@host:~$", "[user@host ~]$"), so a device reached by IP or by name
//! ends up in one file; output before the first prompt (banner, login) is held
//! until it is known. Without a recognisable prompt the session's host is used.
//! Only a prompt that waits for input counts: "word>" at the start of a line of
//! output is a text file on the screen, not another device.
//! Output is turned into plain text with a tiny line emulator (handles \r, \b,
//! erase-line and cursor left/right) so "--More--" prompts and progress bars do
//! not leave garbage.
//!
//! Next to them, an app-wide events log (<logDir>/Vytty-events#YYYY-MM-DD.log)
//! gets one plain line per connection event (connecting, logins, errors,
//! disconnects) of every session, folder sync included.
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

fn day_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}
/// HH:MM:SS, local time.
pub fn time_stamp() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// How serious a connection event is: progress (grey in the terminal),
/// warning (yellow) or error (red).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

/// Text for one log line: escape sequences are removed and other control
/// characters (line breaks in a server's message) become spaces.
pub fn one_line(text: &str) -> String {
    static ESC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b(\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)?|.)").unwrap());
    let plain = ESC.replace_all(text, "");
    let mut out = String::with_capacity(plain.len());
    for c in plain.chars() {
        if c.is_control() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// A line of the events log: "2026-12-03 14:02:11 WARN  [tag] text".
pub fn event_line(stamp: &str, level: Level, tag: &str, text: &str) -> String {
    format!("{stamp} {:<5} [{}] {}\n", level.word(), one_line(tag), one_line(text))
}

pub const EVENTS_LOG: &str = "Vytty-events";

#[derive(Clone, Debug)]
pub struct LogSettings {
    pub enabled: bool,
    pub dir: String,
    pub timestamps: bool,
    pub session_tag: bool,
}

impl Default for LogSettings {
    fn default() -> Self {
        LogSettings { enabled: true, dir: String::new(), timestamps: true, session_tag: true }
    }
}

#[derive(Default)]
struct Queue {
    files: HashMap<PathBuf, String>,
    /// Added since the last write.
    bytes: usize,
}

/// Text kept for files that cannot be written, all together.
const MAX_WAITING: usize = 8 * 1024 * 1024;

/// Called when writing starts to fail (with the reason) and when it works again.
type OnState = Box<dyn Fn(Option<&str>) + Send + Sync>;

/// Writes are batched per file: syncing on every line made busy terminals lag.
pub struct Logger {
    settings: RwLock<LogSettings>,
    default_dir: PathBuf,
    queue: Mutex<Queue>,
    /// Why the last write failed.
    problem: Mutex<Option<String>>,
    on_state: OnceLock<OnState>,
}

impl Logger {
    pub fn new(default_dir: PathBuf) -> Arc<Self> {
        let logger = Arc::new(Logger { settings: RwLock::new(LogSettings::default()), default_dir, queue: Mutex::new(Queue::default()), problem: Mutex::new(None), on_state: OnceLock::new() });
        let weak: Weak<Logger> = Arc::downgrade(&logger);
        std::thread::Builder::new()
            .name("vytty-log-flush".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_millis(500));
                match weak.upgrade() {
                    Some(l) => l.flush(),
                    None => break,
                }
            })
            .ok();
        logger
    }

    /// Applies the "logging" part of the settings.
    pub fn configure(&self, v: &Value) {
        self.flush();
        let before = self.log_dir();
        self.set(v);
        let now = self.log_dir();
        if now != before {
            // What could not be written to the old folder goes to the new one.
            let mut q = self.queue.lock().unwrap();
            for (file, text) in std::mem::take(&mut q.files) {
                let to = file.strip_prefix(&before).map(|rel| now.join(rel)).unwrap_or(file);
                q.files.entry(to).or_default().insert_str(0, &text);
            }
        }
    }

    fn set(&self, v: &Value) {
        let mut s = self.settings.write().unwrap();
        let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
        *s = LogSettings {
            enabled: b("enabled", s.enabled),
            dir: v.get("dir").and_then(|x| x.as_str()).map(String::from).unwrap_or(s.dir.clone()),
            timestamps: b("timestamps", s.timestamps),
            session_tag: b("sessionTag", s.session_tag),
        };
    }

    /// Tells `f` when writing starts to fail and when it works again.
    pub fn on_state(&self, f: impl Fn(Option<&str>) + Send + Sync + 'static) {
        let _ = self.on_state.set(Box::new(f));
    }

    /// Why nothing can be written right now.
    pub fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap().clone()
    }

    pub fn settings(&self) -> LogSettings {
        self.settings.read().unwrap().clone()
    }

    pub fn log_dir(&self) -> PathBuf {
        let s = self.settings.read().unwrap();
        if s.dir.trim().is_empty() {
            self.default_dir.clone()
        } else {
            PathBuf::from(s.dir.trim())
        }
    }

    /// Today's events log file.
    pub fn events_file(&self) -> PathBuf {
        self.log_dir().join(format!("{EVENTS_LOG}#{}.log", day_stamp()))
    }

    /// One line in the events log, unless logging is off. It is only queued
    /// here (the flush thread writes it), so this is cheap to call anywhere.
    pub fn event(&self, tag: &str, level: Level, text: &str) {
        if !self.settings.read().unwrap().enabled {
            return;
        }
        let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.append(self.events_file(), &event_line(&stamp, level, tag, text));
    }

    fn file_for(&self, host: &str) -> PathBuf {
        // A device cannot write to the log of Vytty itself.
        let name = safe_name(host);
        let own = if name.eq_ignore_ascii_case(EVENTS_LOG) { "_" } else { "" };
        self.log_dir().join(format!("{name}{own}#{}.log", day_stamp()))
    }

    fn append(&self, file: PathBuf, text: &str) {
        let flush_now = {
            let mut q = self.queue.lock().unwrap();
            q.files.entry(file).or_default().push_str(text);
            q.bytes += text.len();
            q.bytes > 256 * 1024
        };
        // A folder that does not answer is left to the thread that writes.
        if flush_now && self.problem.lock().unwrap().is_none() {
            self.flush();
        }
    }

    pub fn flush(&self) {
        let files = {
            let mut q = self.queue.lock().unwrap();
            q.bytes = 0;
            std::mem::take(&mut q.files)
        };
        if files.is_empty() {
            return;
        }
        let mut failed: Option<String> = None;
        for (file, text) in files {
            let write = || {
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::OpenOptions::new().create(true).append(true).open(&file)?.write_all(text.as_bytes())
            };
            if let Err(e) = write() {
                failed.get_or_insert_with(|| format!("{}: {e}", file.display()));
                self.keep(file, text);
            }
        }
        let changed = {
            let mut p = self.problem.lock().unwrap();
            let changed = p.is_some() != failed.is_some();
            *p = failed.clone();
            changed
        };
        if changed {
            if let Some(e) = &failed {
                eprintln!("[vytty] log write failed: {e}");
            }
            if let Some(f) = self.on_state.get() {
                f(failed.as_deref());
            }
        }
    }

    /// Not written: back to the front of the queue, for the next try. When
    /// there is too much of it, the oldest lines go.
    fn keep(&self, file: PathBuf, text: String) {
        let mut q = self.queue.lock().unwrap();
        q.files.entry(file).or_default().insert_str(0, &text);
        while q.files.values().map(String::len).sum::<usize>() > MAX_WAITING {
            let Some(t) = q.files.values_mut().max_by_key(|t| t.len()) else { break };
            let mut half = t.len() / 2;
            while !t.is_char_boundary(half) {
                half += 1;
            }
            let cut = t[half..].find('\n').map(|i| half + i + 1).unwrap_or(t.len());
            t.replace_range(..cut, &format!("===== [{} {}] {} KB of the log could not be saved =====\n", day_stamp(), time_stamp(), cut / 1024));
        }
    }
}

pub fn safe_name(s: &str) -> String {
    static BAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
    let replaced = BAD.replace_all(s, "_");
    let trimmed = replaced.trim_end_matches(['.', ' ']);
    let out: String = trimmed.chars().take(100).collect();
    if out.is_empty() {
        "unknown".into()
    } else {
        out
    }
}

// Prompt patterns; the first capture group is the hostname.
static PROMPTS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    [
        // Linux / Juniper / MikroTik: user@host:~$, [user@host dir]$, user@host>, [admin@host] >
        Regex::new(r"^\[?[A-Za-z0-9_.-]+@([A-Za-z0-9][A-Za-z0-9_.-]*)(?::\S*?|\s[^\]\s]*)?\]?\s?[$#>%](?:\s|$)").unwrap(),
        // Cisco IOS / NX-OS / ASA: host#, host(config-if)#, host>
        Regex::new(r"^([A-Za-z0-9][A-Za-z0-9_.-]{0,62})(?:\([A-Za-z0-9_./:-]*\))?[#>]").unwrap(),
    ]
});
static PROMPT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[#>$%\]]\s?$").unwrap());

pub fn host_from_prompt(text: &str, partial: bool) -> Option<String> {
    if partial && !PROMPT_END.is_match(text) {
        return None;
    }
    for re in PROMPTS.iter() {
        if let Some(c) = re.captures(text) {
            let h = &c[1];
            if !h.chars().all(|c| c.is_ascii_digit()) && h.chars().count() > 1 {
                return Some(h.to_string());
            }
        }
    }
    None
}

const HOLD: Duration = Duration::from_secs(30);
const HOLD_BYTES: usize = 512 * 1024;
/// How long a prompt has to stand there to be one that waits for input.
const PROMPT_REST: Duration = Duration::from_millis(200);
/// The furthest column the cursor can be sent to: no terminal is wider.
const MAX_COLUMN: usize = 4096;
/// A longer line is cut in two.
const MAX_LINE: usize = 64 * 1024;

pub struct SessionLog {
    logger: Arc<Logger>,
    name: String,
    enabled: bool,
    fallback: String,
    host: Option<String>,
    held: Vec<String>,
    held_bytes: usize,
    started: Instant,
    line: Vec<char>,
    cursor: usize,
    esc: String,
    /// The last line looks like the prompt of this host, since then.
    prompt: Option<(String, Instant)>,
    /// When the log moved to another device.
    moves: VecDeque<Instant>,
}

impl SessionLog {
    /// fallback: used when no prompt is recognised (session host, serial port...).
    pub fn new(logger: Arc<Logger>, name: &str, descriptor: &str, enabled: bool, fallback: &str) -> Self {
        let mut log = SessionLog {
            logger,
            name: name.to_string(),
            enabled,
            fallback: if fallback.is_empty() { name.to_string() } else { fallback.to_string() },
            host: None,
            held: vec![],
            held_bytes: 0,
            started: Instant::now(),
            line: vec![],
            cursor: 0,
            esc: String::new(),
            prompt: None,
            moves: VecDeque::new(),
        };
        if log.enabled {
            let open = format!("\n===== [{} {}] OPEN  \"{}\" ({}) =====\n", day_stamp(), time_stamp(), name, descriptor);
            log.out(&open);
        }
        log
    }

    fn out(&mut self, text: &str) {
        if let Some(h) = &self.host {
            let f = self.logger.file_for(h);
            self.logger.append(f, text);
            return;
        }
        self.held.push(text.to_string());
        self.held_bytes += text.len();
        if self.held_bytes > HOLD_BYTES {
            let fb = self.fallback.clone();
            self.set_host(&fb);
        }
    }

    /// Starts writing to the file of `host`. A later prompt with another
    /// hostname (ssh/telnet from a jump box to the next device) moves on.
    fn set_host(&mut self, host: &str) {
        if host.is_empty() || self.host.as_deref() == Some(host) {
            return;
        }
        if self.host.is_some() {
            // Nobody visits more devices in a minute; a server that plays with
            // its prompt does not get a file for every name.
            self.moves.retain(|t| t.elapsed() < Duration::from_secs(60));
            if self.moves.len() >= 10 {
                return;
            }
            self.moves.push_back(Instant::now());
        }
        let stamp = format!("[{} {}]", day_stamp(), time_stamp());
        if let Some(prev) = &self.host {
            let (a, b) = (self.logger.file_for(prev), self.logger.file_for(host));
            self.logger.append(a, &format!("----- {stamp} \"{}\" continues on {host} -----\n", self.name));
            self.logger.append(b, &format!("\n----- {stamp} \"{}\" continued from {prev} -----\n", self.name));
        }
        self.host = Some(host.to_string());
        if !self.held.is_empty() {
            let f = self.logger.file_for(host);
            let text = std::mem::take(&mut self.held).join("");
            self.held_bytes = 0;
            self.logger.append(f, &text);
        }
    }

    /// Called about once a second: after 30 s without a prompt, use the fallback name.
    pub fn tick(&mut self) {
        self.at_prompt(PROMPT_REST);
        if self.enabled && self.host.is_none() && self.started.elapsed() >= HOLD {
            let fb = self.fallback.clone();
            self.set_host(&fb);
        }
    }

    /// Nothing came after the prompt for `rest`: it is one.
    fn at_prompt(&mut self, rest: Duration) {
        if self.prompt.as_ref().is_some_and(|(_, since)| since.elapsed() >= rest) {
            if let Some((h, _)) = self.prompt.take() {
                self.set_host(&h);
            }
        }
    }

    fn prefix(&self) -> String {
        let s = self.logger.settings();
        let mut p = String::new();
        if s.timestamps {
            p.push_str(&format!("[{}] ", time_stamp()));
        }
        if s.session_tag {
            p.push_str(&format!("[{}] ", self.name));
        }
        p
    }

    fn emit_line(&mut self) {
        let text: String = self.line.iter().collect::<String>().trim_end().to_string();
        self.line.clear();
        self.cursor = 0;
        let line = format!("{}{}\n", self.prefix(), text);
        self.out(&line);
    }

    fn put_char(&mut self, ch: char) {
        if self.cursor >= MAX_LINE {
            self.emit_line();
        }
        if self.cursor < self.line.len() {
            self.line[self.cursor] = ch;
        } else {
            while self.line.len() < self.cursor {
                self.line.push(' ');
            }
            self.line.push(ch);
        }
        self.cursor += 1;
    }

    fn handle_csi(&mut self, seq: &str) {
        let final_ch = seq.chars().last().unwrap_or(' ');
        let params: String = seq.chars().skip(2).take(seq.chars().count().saturating_sub(3)).collect();
        let digits: String = params.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        let n: Option<usize> = digits.parse().ok();
        let count = n.unwrap_or(1);
        match final_ch {
            'K' => match n.unwrap_or(0) {
                0 => {
                    let keep = self.line.len().min(self.cursor);
                    self.line.truncate(keep);
                }
                2 => self.line.clear(),
                _ => {}
            },
            'D' => self.cursor = self.cursor.saturating_sub(count),
            // Not further than the text goes, or than a screen is wide.
            'C' => self.cursor = self.cursor.saturating_add(count).min(self.line.len().max(MAX_COLUMN)),
            'G' => self.cursor = count.saturating_sub(1).min(self.line.len().max(MAX_COLUMN)),
            _ => {}
        }
    }

    pub fn write(&mut self, text: &str) {
        if !self.enabled || !self.logger.settings().enabled {
            return;
        }
        self.at_prompt(PROMPT_REST);
        self.prompt = None;
        for ch in text.chars() {
            if !self.esc.is_empty() {
                self.esc.push(ch);
                let s: Vec<char> = self.esc.chars().collect();
                let second = s.get(1).copied().unwrap_or(' ');
                if s.len() == 2 && !matches!(second, '[' | ']' | '(' | ')') {
                    self.esc.clear();
                } else if second == '[' && s.len() > 2 && ('@'..='~').contains(&ch) {
                    let seq = std::mem::take(&mut self.esc);
                    self.handle_csi(&seq);
                } else if (second == ']' && (ch == '\x07' || self.esc.ends_with("\x1b\\"))) || (matches!(second, '(' | ')') && s.len() == 3) || s.len() > 256 {
                    self.esc.clear();
                }
                continue;
            }
            match ch {
                '\x1b' => self.esc.push(ch),
                '\n' => self.emit_line(),
                '\r' => self.cursor = 0,
                '\x08' => self.cursor = self.cursor.saturating_sub(1),
                '\t' => self.put_char('\t'),
                c if c < ' ' || c == '\x7f' => {}
                c => self.put_char(c),
            }
        }
        // A prompt waiting for input is the last, unterminated line.
        if !self.line.is_empty() && self.line.len() < 200 {
            let joined: String = self.line.iter().collect();
            let t = joined.trim_end();
            let candidate = if t.len() < joined.len() { format!("{t} ") } else { joined.clone() };
            self.prompt = host_from_prompt(&candidate, true).map(|h| (h, Instant::now()));
        }
    }

    pub fn close(&mut self, reason: &str) {
        if !self.enabled {
            return;
        }
        self.at_prompt(Duration::ZERO);
        if !self.line.is_empty() {
            self.emit_line();
        }
        if self.host.is_none() {
            let fb = self.fallback.clone();
            self.set_host(&fb);
        }
        let text = format!(
            "===== [{} {}] CLOSE \"{}\"{} =====\n",
            day_stamp(),
            time_stamp(),
            self.name,
            if reason.is_empty() { String::new() } else { format!(" ({reason})") }
        );
        self.out(&text);
        self.logger.flush();
        self.enabled = false;
    }
}

/// Default file name for a session that has not shown a prompt yet.
pub fn fallback_host(session: &Value) -> String {
    let s = |k: &str| crate::util::s(session.get(k));
    match s("protocol").as_str() {
        "local" => gethostname::gethostname().to_string_lossy().to_string(),
        "serial" => {
            let p = s("serialPath");
            let base = p.rsplit(['/', '\\']).next().unwrap_or("").to_string();
            if base.is_empty() {
                "serial".into()
            } else {
                base
            }
        }
        _ => [s("host"), s("name")].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "session".into()),
    }
}

pub fn read_dir_file_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prompts() {
        assert_eq!(host_from_prompt("core-sw01#", true).as_deref(), Some("core-sw01"));
        assert_eq!(host_from_prompt("core-sw01(config-if)#", true).as_deref(), Some("core-sw01"));
        assert_eq!(host_from_prompt("admin@web01:~$ ", true).as_deref(), Some("web01"));
        assert_eq!(host_from_prompt("[root@db1 tmp]# ", true).as_deref(), Some("db1"));
        assert_eq!(host_from_prompt("Password:", true), None);
        assert_eq!(host_from_prompt("12345#", true), None);
        assert_eq!(safe_name("a/b:c. "), "a_b_c");
    }

    #[test]
    fn one_file_per_device_and_day_with_line_editing() {
        let dir = std::env::temp_dir().join(format!("vytty-log-{}", crate::util::uid()));
        let logger = Logger::new(dir.clone());
        logger.configure(&json!({ "timestamps": false, "sessionTag": true }));
        let mut log = SessionLog::new(logger.clone(), "core", "ssh admin@10.0.0.1:22", true, "10.0.0.1");
        log.write("banner\r\nUsername: admin\r\nSW1#show ver\x08\x08\x08\x08\x08\x08\x08\x08show run\r\n --More-- \r          \r interface Gi1\r\nSW1#");
        log.close("Closed by user");
        let names = read_dir_file_names(&dir);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("SW1#"));
        let text = std::fs::read_to_string(dir.join(&names[0])).unwrap();
        assert!(text.contains("OPEN  \"core\""));
        assert!(text.contains("[core] banner\n"));
        assert!(text.contains("[core] SW1#show run\n"), "{text}");
        assert!(text.contains("[core]  interface Gi1\n"), "{text}");
        assert!(text.contains("CLOSE \"core\" (Closed by user)"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn output_that_looks_like_a_prompt_is_not_one() {
        let dir = std::env::temp_dir().join(format!("vytty-log-{}", crate::util::uid()));
        let logger = Logger::new(dir.clone());
        let rest = || std::thread::sleep(PROMPT_REST + Duration::from_millis(20));
        let mut log = SessionLog::new(logger.clone(), "box", "ssh", true, "10.0.0.1");
        log.write("Welcome\r\nadmin@box1:~$ ");
        rest();
        log.write("cat page.html\r\nbr>\r\nspan> text\r\nissue#12\r\nadmin@box1:~$ ");
        rest();
        log.write("ssh sw1\r\nVytty-events#");
        rest();
        log.write("exit\r\n");
        for i in 0..50 {
            log.write(&format!("host{i}#"));
            log.write("\r\n");
        }
        log.close("");
        let mut names: Vec<String> = read_dir_file_names(&dir).into_iter().map(|n| n.split('#').next().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Vytty-events_", "box1"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cursor_cannot_leave_the_screen() {
        let dir = std::env::temp_dir().join(format!("vytty-log-{}", crate::util::uid()));
        let logger = Logger::new(dir.clone());
        logger.configure(&json!({ "timestamps": false, "sessionTag": false }));
        let mut log = SessionLog::new(logger.clone(), "x", "telnet", true, "x");
        log.write("a\x1b[30000000Cb\x1b[18446744073709551615C\x1b[60000000Gc\r\n\x1b[5Gd\r\n");
        assert!(log.line.capacity() <= 2 * MAX_COLUMN + 2, "{}", log.line.capacity());
        for _ in 0..300 {
            log.write(&"y".repeat(1000));
        }
        assert!(log.line.len() <= MAX_LINE);
        log.close("");
        let text = std::fs::read_to_string(logger.file_for("x")).unwrap();
        assert!(text.contains("\n    d\n"));
        assert_eq!(text.matches('y').count(), 300_000);
        assert!(text.len() < 330_000, "{}", text.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_that_is_away_loses_nothing() {
        let dir = std::env::temp_dir().join(format!("vytty-log-{}", crate::util::uid()));
        std::fs::create_dir_all(&dir).unwrap();
        let logs = dir.join("logs");
        std::fs::write(&logs, "a file in the way").unwrap();
        let logger = Logger::new(logs.clone());
        let states = Arc::new(Mutex::new(vec![]));
        let s2 = states.clone();
        logger.on_state(move |p| s2.lock().unwrap().push(p.is_some()));
        logger.event("a", Level::Info, "first");
        logger.flush();
        assert!(logger.problem().is_some());
        logger.event("a", Level::Info, "second");
        logger.flush();
        std::fs::remove_file(&logs).unwrap();
        logger.flush();
        assert!(logger.problem().is_none());
        assert_eq!(*states.lock().unwrap(), [true, false]);
        let text = std::fs::read_to_string(logger.events_file()).unwrap();
        assert!(text.find("first").unwrap() < text.find("second").unwrap(), "{text}");

        // Another folder is chosen while the first one is away.
        std::fs::remove_dir_all(&logs).unwrap();
        std::fs::write(&logs, "in the way again").unwrap();
        logger.event("a", Level::Info, "third");
        logger.configure(&json!({ "dir": dir.join("other").to_string_lossy() }));
        logger.flush();
        assert!(std::fs::read_to_string(logger.events_file()).unwrap().contains("third"));
        // It does not grow for ever.
        for _ in 0..20 {
            logger.keep(dir.join("x.log"), format!("{}\n", "z".repeat(99)).repeat(10_000));
        }
        let waiting = logger.queue.lock().unwrap().files.values().map(String::len).sum::<usize>();
        assert!(waiting <= MAX_WAITING && waiting > MAX_WAITING / 4, "{waiting}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn event_lines_are_one_plain_line() {
        assert_eq!(one_line("a\r\nb \x1b[31mred\x1b[0m \x1b]0;title\x07end\t"), "a b red end");
        assert_eq!(
            event_line("2026-12-03 14:02:11", Level::Warn, "sw1 (ssh admin@h:22)", "Password\nnot accepted"),
            "2026-12-03 14:02:11 WARN  [sw1 (ssh admin@h:22)] Password not accepted\n"
        );
        assert_eq!(event_line("t", Level::Error, "x", "y"), "t ERROR [x] y\n");
    }

    #[test]
    fn events_log_respects_logging_enabled() {
        let dir = std::env::temp_dir().join(format!("vytty-events-{}", crate::util::uid()));
        let logger = Logger::new(dir.clone());
        logger.event("sw1", Level::Info, "Connecting to h:22");
        logger.configure(&json!({ "enabled": false }));
        logger.event("sw1", Level::Error, "not written");
        logger.configure(&json!({ "enabled": true }));
        logger.flush();
        let file = logger.events_file();
        assert!(file.file_name().unwrap().to_string_lossy().starts_with("Vytty-events#"), "{file:?}");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(" INFO  [sw1] Connecting to h:22\n"), "{text}");
        assert!(!text.contains("not written"), "{text}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fallbacks() {
        assert_eq!(fallback_host(&json!({"protocol": "serial", "serialPath": "/dev/ttyUSB0"})), "ttyUSB0");
        assert_eq!(fallback_host(&json!({"protocol": "ssh", "host": "", "name": "x"})), "x");
    }
}
