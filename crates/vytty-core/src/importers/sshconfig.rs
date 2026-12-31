//! OpenSSH client configuration (~/.ssh/config), read the way ssh does: every
//! name on a "Host" line becomes an SSH session, put together from all the
//! blocks that match it, in the order of the file; the first value wins.
//! ProxyJump (and "ssh -W" as ProxyCommand) becomes a chain of jump hosts,
//! LocalForward and DynamicForward become port forwards. What has no equivalent
//! (Match blocks, Include, RemoteForward, another ProxyCommand) is listed.
use super::common::{decode_text, TreeBuilder};
use crate::util::{jnum, Obj};
use anyhow::Result;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

/// The words of a line; a "#" where a word would start begins a comment.
fn words(line: &str) -> Vec<String> {
    let mut out = vec![];
    let mut it = line.chars().peekable();
    loop {
        while it.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = it.peek() else { return out };
        if first == '#' {
            return out;
        }
        let mut word = String::new();
        let mut quote: Option<char> = None;
        while let Some(&c) = it.peek() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => word.push(c),
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c.is_whitespace() => break,
                None => word.push(c),
            }
            it.next();
        }
        out.push(word);
    }
}

fn home() -> String {
    dirs::home_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

fn expand_home(p: &str) -> String {
    static TILDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^~($|[\\/])").unwrap());
    let h = home();
    let t = TILDE.replace(p, |c: &regex::Captures| format!("{h}{}", &c[1]));
    t.replace("%d", &h)
}

struct Block {
    patterns: Vec<String>,
    /// Keyword (lower case) and its arguments, in the order of the file.
    lines: Vec<(String, Vec<String>)>,
}

/// The options of one host.
#[derive(Default)]
struct Opts {
    single: HashMap<String, String>,
    local: Vec<Vec<String>>,
    dynamic: Vec<Vec<String>>,
    remote: usize,
}

impl Opts {
    fn get(&self, k: &str) -> Option<&str> {
        self.single.get(k).map(|s| s.as_str()).filter(|s| !s.is_empty())
    }
}

#[derive(Default)]
struct Left {
    matches: usize,
    includes: Vec<String>,
}

fn parse_blocks(text: &str) -> (Vec<Block>, Left) {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z0-9]+)(?:\s*=\s*|\s+)(.*)$").unwrap());
    // What stands before the first "Host" is for every host.
    let mut blocks = vec![Block { patterns: vec!["*".into()], lines: vec![] }];
    let mut left = Left::default();
    let mut skipping = false;
    for raw in text.lines() {
        let line = raw.trim();
        let Some(m) = KEY.captures(line) else { continue };
        let key = m[1].to_lowercase();
        let args = words(&m[2]);
        match key.as_str() {
            "host" => {
                blocks.push(Block { patterns: args, lines: vec![] });
                skipping = false;
            }
            "match" => {
                skipping = !(args.len() == 1 && args[0].eq_ignore_ascii_case("all"));
                if skipping {
                    left.matches += 1;
                } else {
                    blocks.push(Block { patterns: vec!["*".into()], lines: vec![] });
                }
            }
            "include" => left.includes.extend(args),
            _ if skipping => {}
            // The command as it is written, quotes included.
            "proxycommand" => blocks.last_mut().unwrap().lines.push((key, vec![m[2].trim().to_string()])),
            _ => blocks.last_mut().unwrap().lines.push((key, args)),
        }
    }
    (blocks, left)
}

fn is_pattern(p: &str) -> bool {
    p.contains(['*', '?', '!'])
}

/// "*" and "?" as in the ssh configuration.
fn matches(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

fn applies(b: &Block, name: &str) -> bool {
    let mut yes = false;
    for p in &b.patterns {
        match p.strip_prefix('!') {
            Some(no) if matches(no, name) => return false,
            Some(_) => {}
            None => yes = yes || matches(p, name),
        }
    }
    yes
}

fn options(blocks: &[Block], name: &str) -> Opts {
    let mut o = Opts::default();
    for (key, args) in blocks.iter().filter(|b| applies(b, name)).flat_map(|b| &b.lines) {
        match key.as_str() {
            "localforward" => o.local.push(args.clone()),
            "dynamicforward" => o.dynamic.push(args.clone()),
            "remoteforward" => o.remote += 1,
            // Whichever of the two comes first.
            "proxyjump" | "proxycommand" => {
                if !o.single.contains_key("proxyjump") && !o.single.contains_key("proxycommand") {
                    o.single.insert(key.clone(), args.join(" "));
                }
            }
            // Of several key files, the first.
            _ => {
                o.single.entry(key.clone()).or_insert_with(|| args.join(" "));
            }
        }
    }
    o
}

fn is_none(v: &str) -> bool {
    v.eq_ignore_ascii_case("none")
}

/// "8080", "host:8080", "[::1]:8080", "host/8080"
fn address(v: &str) -> Option<(String, u64)> {
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(.*)[:/])?([0-9]{1,5})$").unwrap());
    let c = AT.captures(v.trim())?;
    let port = c[2].parse::<u64>().ok().filter(|p| (1..=65535).contains(p))?;
    Some((c.get(1).map(|m| m.as_str().trim_matches(['[', ']']).to_string()).unwrap_or_default(), port))
}

/// The forwards, and how many cannot be one here (sockets, port 0).
fn forwards_of(o: &Opts) -> (Vec<Value>, usize) {
    let listen = |v: Option<&String>| {
        let (h, port) = address(v?)?;
        Some((match h.as_str() { "" | "localhost" => "127.0.0.1".to_string(), "*" => "0.0.0.0".to_string(), _ => h }, port))
    };
    let mut out = vec![];
    for a in &o.local {
        if let (Some((lh, lp)), Some((dh, dp))) = (listen(a.first()), a.get(1).and_then(|d| address(d)).filter(|(h, _)| !h.is_empty())) {
            out.push(json!({ "type": "L", "listenHost": lh, "listenPort": lp, "destHost": dh, "destPort": dp }));
        }
    }
    for a in &o.dynamic {
        if let Some((lh, lp)) = listen(a.first()) {
            out.push(json!({ "type": "D", "listenHost": lh, "listenPort": lp }));
        }
    }
    let left = o.local.len() + o.dynamic.len() - out.len();
    (out, left)
}

/// "[user@]host[:port]" or "ssh://..."
#[derive(Clone, PartialEq)]
struct Hop {
    user: String,
    name: String,
    port: Option<u64>,
}

fn hop(v: &str) -> Option<Hop> {
    let v = v.trim().trim_start_matches("ssh://").trim_end_matches('/');
    let (user, rest) = v.rsplit_once('@').unwrap_or(("", v));
    let (name, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, p)) => (h, p.strip_prefix(':').and_then(|p| p.parse().ok())),
        None => match rest.split_once(':') {
            Some((h, p)) if !p.contains(':') => (h, p.parse().ok()),
            _ => (rest, None),
        },
    };
    (!name.is_empty()).then(|| Hop { user: user.into(), name: name.into(), port })
}

/// "ssh -W %h:%p jump": what ProxyJump was before it existed.
fn hop_of_command(cmd: &str) -> Option<Hop> {
    let all = words(cmd);
    let mut it = all.iter();
    let program = it.next()?.rsplit(['/', '\\']).next()?.to_lowercase();
    if program.trim_end_matches(".exe") != "ssh" {
        return None;
    }
    let (mut target, mut through, mut user, mut port) = (None, false, String::new(), None);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-W" => through = matches!(it.next()?.as_str(), "%h:%p" | "[%h]:%p"),
            "-q" | "-T" | "-a" | "-x" => {}
            "-l" => user = it.next()?.clone(),
            "-p" => port = Some(it.next()?.parse().ok()?),
            x if x.starts_with('-') || target.is_some() => return None,
            x => target = Some(hop(x)?),
        }
    }
    let mut h = target.filter(|_| through)?;
    if h.user.is_empty() {
        h.user = user;
    }
    h.port = h.port.or(port);
    Some(h)
}

struct Import<'a> {
    blocks: &'a [Block],
    tree: TreeBuilder,
    /// Session ids by the names that stand in the file.
    ids: HashMap<String, String>,
    /// Jump hosts made for a ProxyJump, by the way to them.
    jumps: HashMap<String, String>,
}

impl Import<'_> {
    fn session(&self, name: &str, o: &Opts) -> Obj {
        let host = o.get("hostname").unwrap_or(name).replace("%h", name).replace("%%", "%");
        let port = o.get("port").and_then(|p| p.parse::<f64>().ok()).unwrap_or(22.0);
        let mut s = Obj::new();
        s.insert("name".into(), json!(name));
        s.insert("protocol".into(), json!("ssh"));
        s.insert("host".into(), json!(host));
        s.insert("port".into(), jnum(port));
        s.insert("username".into(), json!(o.get("user").unwrap_or_default()));
        if let Some(k) = o.get("identityfile").filter(|k| !is_none(k)) {
            s.insert("keyPath".into(), json!(expand_home(k)));
        }
        let agent = o.get("identityagent");
        let forwarded = o.get("forwardagent").is_some_and(|v| !v.eq_ignore_ascii_case("no"));
        if !agent.is_some_and(is_none) && (agent.is_some() || forwarded) {
            s.insert("useAgent".into(), json!(true));
        }
        s
    }

    /// The jump host a session needs, as a session id. `from`: the names on the
    /// way here (a "Host *" block sends the jump host to itself).
    fn jump_for(&mut self, o: &Opts, from: &[String]) -> Option<String> {
        let hops: Vec<Hop> = match (o.get("proxyjump"), o.get("proxycommand")) {
            (Some(j), _) if !is_none(j) => j.split(',').filter_map(hop).collect(),
            (_, Some(c)) if !is_none(c) => hop_of_command(c).into_iter().collect(),
            _ => return None,
        };
        if from.len() > 8 || hops.first().is_some_and(|h| from.contains(&h.name)) {
            return None;
        }
        let mut before: Option<String> = None;
        let mut way = String::new();
        for (i, h) in hops.iter().enumerate() {
            way = format!("{way}>{}@{}:{}", h.user, h.name, h.port.unwrap_or(0));
            // A host of the file as it stands there.
            if let Some(id) = self.ids.get(&h.name).filter(|_| i == 0 && h.user.is_empty() && h.port.is_none()) {
                before = Some(id.clone());
                continue;
            }
            let id = match self.jumps.get(&way) {
                Some(id) => id.clone(),
                None => {
                    let opts = options(self.blocks, &h.name);
                    let mut s = self.session(&h.name, &opts);
                    if !h.user.is_empty() {
                        s.insert("username".into(), json!(h.user));
                    }
                    if let Some(p) = h.port {
                        s.insert("port".into(), json!(p));
                    }
                    let user = if h.user.is_empty() { String::new() } else { format!("{}@", h.user) };
                    let port = h.port.map(|p| format!(":{p}")).unwrap_or_default();
                    s.insert("name".into(), json!(format!("jump {user}{}{port}", h.name)));
                    let folder = self.tree.folder(&["Jump hosts"]);
                    s.insert("folderId".into(), json!(folder));
                    let mut names = from.to_vec();
                    names.push(h.name.clone());
                    let through = if i == 0 { self.jump_for(&opts, &names) } else { before.clone() };
                    if let Some(t) = through {
                        s.insert("jumpId".into(), json!(t));
                    }
                    let id = self.tree.add(s, "SSH jump host");
                    self.jumps.insert(way.clone(), id.clone());
                    id
                }
            };
            before = Some(id);
        }
        before
    }
}

pub fn parse(input: &[u8]) -> Result<Obj> {
    let (blocks, left) = parse_blocks(&decode_text(input));
    let mut im = Import { blocks: &blocks, tree: TreeBuilder::new(Some("SSH config")), ids: HashMap::new(), jumps: HashMap::new() };
    let mut seen: HashSet<&str> = HashSet::new();
    let mut made: Vec<(String, String, Opts)> = vec![];
    for b in &blocks {
        // Several names for one address on a line ("Host core-sw01 core").
        let mut same: HashMap<String, String> = HashMap::new();
        for name in b.patterns.iter().filter(|p| !is_pattern(p)) {
            if !seen.insert(name) {
                continue;
            }
            let o = options(&blocks, name);
            let mut s = im.session(name, &o);
            let (forwards, bad) = forwards_of(&o);
            if !forwards.is_empty() {
                s.insert("forwards".into(), Value::Array(forwards));
            }
            let mut what = s.clone();
            what.remove("name");
            let what = format!("{}|{:?}|{:?}", json!(what), o.get("proxyjump"), o.get("proxycommand"));
            if let Some(id) = same.get(&what) {
                let first = im.tree.session_mut(id).expect("session");
                let notes = crate::util::s(first.get("notes"));
                first.insert("notes".into(), json!(if notes.starts_with("Also: ") { format!("{notes}, {name}") } else { format!("Also: {name}") }));
                im.ids.insert(name.clone(), id.clone());
                continue;
            }
            if o.remote > 0 {
                im.tree.notes.push(format!("{name}: RemoteForward left out"));
            }
            if bad > 0 {
                im.tree.notes.push(format!("{name}: a port forward left out"));
            }
            let id = im.tree.add(s, "SSH");
            same.insert(what, id.clone());
            im.ids.insert(name.clone(), id.clone());
            made.push((name.clone(), id, o));
        }
    }
    for (name, id, o) in &made {
        if let Some(j) = im.jump_for(o, std::slice::from_ref(name)) {
            im.tree.session_mut(id).expect("session").insert("jumpId".into(), json!(j));
        }
        if let Some(cmd) = o.get("proxycommand").filter(|c| !is_none(c) && hop_of_command(c).is_none()) {
            im.tree.notes.push(format!("{name}: ProxyCommand left out"));
            let s = im.tree.session_mut(id).expect("session");
            let notes = [crate::util::s(s.get("notes")), format!("ProxyCommand {cmd}")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
            s.insert("notes".into(), json!(notes));
        }
    }
    if left.matches > 0 {
        im.tree.notes.push(format!("{} Match block{} left out", left.matches, if left.matches == 1 { "" } else { "s" }));
    }
    for f in &left.includes {
        im.tree.notes.push(format!("Include {f}: import that file as well"));
    }
    let mut res = im.tree.result();
    if let Some(Value::Object(stats)) = res.get_mut("stats") {
        stats.insert("skippedBlocks".into(), json!({ "match": left.matches, "include": left.includes.len() }));
    }
    Ok(res)
}

pub fn default_path() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".ssh").join("config")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(text: &str) -> (Vec<Value>, Vec<String>) {
        let r = parse(text.as_bytes()).unwrap();
        let warnings = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
        (r["sessions"].as_array().unwrap().clone(), warnings)
    }
    fn by<'a>(all: &'a [Value], name: &str) -> &'a Value {
        all.iter().find(|s| s["name"] == json!(name)).unwrap_or_else(|| panic!("{name} in {all:#?}"))
    }

    #[test]
    fn patterns_like_ssh() {
        for (p, n, yes) in [("*", "a", true), ("web-?", "web-1", true), ("web-?", "web-12", false), ("*.lab", "a.lab", true), ("a*b*c", "axxbyyc", true), ("a*b*c", "axxbyy", false), ("web", "web1", false)] {
            assert_eq!(matches(p, n), yes, "{p} {n}");
        }
    }

    #[test]
    fn every_name_from_all_matching_blocks() {
        let (all, _) = import(
            "User everyone\nHost web1 web2 web3\n  Port 2201\nHost prod-*\n  ProxyJump bastion\n  User deploy\nHost prod-db\n  HostName 10.0.0.5\nHost web1\n  User late\n  IdentityFile \"~/my keys/id #1\"\nHost * !web2\n  Port 2222\nHost bastion\n  HostName b.example.com\nHost jan\n  User jan#2 # the second\n",
        );
        assert_eq!(all.len(), 6, "{all:#?}");
        assert!(["web1", "web2", "web3"].iter().all(|n| by(&all, n)["port"] == json!(2201)));
        // What stands first wins, as in ssh.
        assert_eq!(by(&all, "web1")["username"], json!("everyone"));
        assert!(by(&all, "web1")["keyPath"].as_str().unwrap().ends_with("my keys/id #1"));
        let db = by(&all, "prod-db");
        assert_eq!((&db["host"], &db["port"], &db["jumpId"]), (&json!("10.0.0.5"), &json!(2222), &by(&all, "bastion")["id"]));
        let (all, _) = import("Host jan\n  User jan#2 # the second\nHost jan\n Port 23\n");
        assert_eq!((all.len(), &all[0]["username"], &all[0]["port"]), (1, &json!("jan#2"), &json!(23)));
    }

    #[test]
    fn jump_hosts_keep_user_port_and_order() {
        let (all, _) = import("Host a\n  ProxyJump root@bastion:2222\nHost b\n  ProxyJump one,two.example.com\nHost c\n  ProxyCommand ssh -q -W %h:%p bastion\nHost one\n  HostName 10.0.0.1\nHost bastion\n  HostName 10.0.0.2\nHost *\n  ProxyJump bastion\n");
        let of = |id: &Value| all.iter().find(|s| s["id"] == *id).unwrap();
        let a = of(&by(&all, "a")["jumpId"]);
        assert_eq!((&a["host"], &a["port"], &a["username"]), (&json!("10.0.0.2"), &json!(2222), &json!("root")));
        assert!(a.get("jumpId").is_none(), "the jump host does not go through itself");
        let two = of(&by(&all, "b")["jumpId"]);
        assert_eq!((&two["host"], &two["jumpId"]), (&json!("two.example.com"), &by(&all, "one")["id"]));
        assert_eq!(by(&all, "c")["jumpId"], by(&all, "bastion")["id"]);
        assert!(by(&all, "bastion").get("jumpId").is_none());
        assert_eq!(by(&all, "one")["jumpId"], by(&all, "bastion")["id"]);
    }

    #[test]
    fn what_is_left_out_is_named() {
        let (all, warnings) = import("Include config.d/*\nMatch user x\n  Port 1\nMatch all\n  User u\nHost a\n  ProxyCommand nc -X 5 -x proxy:1080 %h %p\n  RemoteForward 80 localhost:80\n  LocalForward *:8080 [::1]:80\n  LocalForward /tmp/s /tmp/t\n  IdentityAgent none\n  ForwardAgent yes\n");
        assert_eq!(warnings, ["a: RemoteForward left out", "a: a port forward left out", "a: ProxyCommand left out", "1 Match block left out", "Include config.d/*: import that file as well"]);
        let a = &all[0];
        assert_eq!((&a["username"], &a["port"], a.get("useAgent")), (&json!("u"), &json!(22), None));
        assert_eq!(a["forwards"], json!([{ "type": "L", "listenHost": "0.0.0.0", "listenPort": 8080, "destHost": "::1", "destPort": 80 }]));
        assert!(a["notes"].as_str().unwrap().contains("nc -X 5"));
    }
}
