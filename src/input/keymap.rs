//! Key sequences and bindings. Keys are normalised to vim-style tokens:
//! printable characters as themselves ("j", "G", "+"), everything else in
//! angle brackets ("<C-d>", "<C-F>", "<Space>", "<S-Space>", "<Esc>").

use std::collections::{HashMap, HashSet};

use super::command::Command;
use super::counts::Count;

pub type KeySeq = Vec<String>;

/// Parse a binding like "gg", "<C-d>", "m<Tab>" into normalised tokens.
pub fn parse_sequence(s: &str) -> Result<KeySeq, String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
            && end > 1
        {
            out.push(normalize_special(&rest[1..end])?);
            rest = &rest[end + 1..];
            continue;
        }
        out.push(c.to_string());
        rest = &rest[c.len_utf8()..];
    }
    if out.is_empty() {
        return Err("empty key sequence".into());
    }
    Ok(out)
}

/// Normalise the inside of "<...>": modifier order C, A, D, S; shift on a
/// letter becomes an uppercase letter ("<C-S-f>" == "<C-F>").
fn normalize_special(inner: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = inner.split('-').collect();
    // "<C-->" means Ctrl + '-'.
    if inner.ends_with("--") {
        parts.truncate(parts.len() - 2);
        parts.push("-");
    }
    let key = parts.pop().filter(|k| !k.is_empty()).ok_or("missing key")?;
    let (mut ctrl, mut alt, mut cmd, mut shift) = (false, false, false, false);
    for m in parts {
        match m.to_ascii_uppercase().as_str() {
            "C" => ctrl = true,
            "A" | "M" => alt = true,
            "D" => cmd = true,
            "S" => shift = true,
            other => return Err(format!("unknown modifier '{other}' in <{inner}>")),
        }
    }

    let mut key = if key.chars().count() == 1 {
        key.to_owned()
    } else {
        canonical_key_name(key).ok_or_else(|| format!("unknown key <{inner}>"))?
    };
    if key.chars().count() == 1 {
        let c = key.chars().next().unwrap();
        if shift && c.is_ascii_alphabetic() {
            key = c.to_ascii_uppercase().to_string();
            shift = false;
        }
        if !(ctrl || alt || cmd || shift) {
            return Ok(key);
        }
    }

    let mut s = String::from("<");
    for (on, m) in [(ctrl, "C-"), (alt, "A-"), (cmd, "D-"), (shift, "S-")] {
        if on {
            s.push_str(m);
        }
    }
    s.push_str(&key);
    s.push('>');
    Ok(s)
}

/// Punctuation keys by name: `<D-,>` can also be written `<D-Comma>`.
/// Tokens always use the character.
const PUNCTUATION: &[(&str, &str)] = &[
    ("Colon", ":"),
    ("Comma", ","),
    ("Minus", "-"),
    ("Period", "."),
    ("Plus", "+"),
    ("Equals", "="),
    ("Semicolon", ";"),
    ("Backslash", "\\"),
    ("Slash", "/"),
    ("Pipe", "|"),
    ("Questionmark", "?"),
    ("Exclamationmark", "!"),
    ("OpenBracket", "["),
    ("CloseBracket", "]"),
    ("OpenCurlyBracket", "{"),
    ("CloseCurlyBracket", "}"),
    ("Backtick", "`"),
    ("Quote", "'"),
];

/// The character of a punctuation key's name ("Comma" → ",").
pub fn punctuation(name: &str) -> Option<&'static str> {
    PUNCTUATION
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, c)| *c)
}

fn canonical_key_name(name: &str) -> Option<String> {
    const NAMES: &[&str] = &[
        "Space", "Esc", "Tab", "CR", "BS", "Del", "Copy", "Up", "Down", "Left", "Right", "Home",
        "End", "PageUp", "PageDown",
    ];
    if let Some(c) = punctuation(name) {
        return Some(c.to_owned());
    }
    let lower = name.to_ascii_lowercase();
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=35).contains(&n)
    {
        return Some(format!("F{n}"));
    }
    let alias = match lower.as_str() {
        "enter" | "return" => "CR",
        "escape" => "Esc",
        "backspace" => "BS",
        "delete" => "Del",
        "lt" => return Some("<".into()),
        _ => "",
    };
    if !alias.is_empty() {
        return Some(alias.into());
    }
    NAMES
        .iter()
        .find(|n| n.to_ascii_lowercase() == lower)
        .copied()
        .or_else(|| super::key_name(name))
        .map(str::to_owned)
}

/// A sequence in config notation, which `parse_sequence` reads back: the
/// tokens joined, with a literal `<` written `<lt>`.
pub fn seq_to_string(seq: &[String]) -> String {
    seq.iter()
        .map(|t| if t == "<" { "<lt>" } else { t.as_str() })
        .collect()
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Keymap {
    bindings: HashMap<KeySeq, Command>,
    prefixes: HashSet<KeySeq>,
}

enum Lookup<'a> {
    Exact(&'a Command),
    Prefix,
    None,
}

impl Keymap {
    /// Bind a built-in sequence (panics on invalid notation).
    pub fn bind(&mut self, seq: &str, cmd: Command) {
        let seq = parse_sequence(seq).expect("invalid built-in key sequence");
        self.bind_parsed(seq, cmd);
    }

    pub fn bind_parsed(&mut self, seq: KeySeq, cmd: Command) {
        for i in 1..seq.len() {
            self.prefixes.insert(seq[..i].to_vec());
        }
        self.bindings.insert(seq, cmd);
    }

    pub fn unbind(&mut self, seq: &[String]) {
        self.bindings.remove(seq);
        self.prefixes = self
            .bindings
            .keys()
            .flat_map(|s| (1..s.len()).map(|i| s[..i].to_vec()))
            .collect();
    }

    #[cfg(test)]
    pub fn get(&self, seq: &[String]) -> Option<&Command> {
        self.bindings.get(seq)
    }

    /// The sequences bound to `cmd`, shortest and plainest first.
    pub fn keys_for(&self, cmd: &Command) -> Vec<KeySeq> {
        let mut seqs: Vec<KeySeq> = self
            .bindings
            .iter()
            .filter(|(_, c)| *c == cmd)
            .map(|(seq, _)| seq.clone())
            .collect();
        seqs.sort_by_key(|seq| {
            let s = seq.concat();
            (s.starts_with('<'), s.len(), s)
        });
        seqs
    }

    /// Every bound command, once each.
    pub fn commands(&self) -> Vec<Command> {
        let mut out: Vec<Command> = Vec::new();
        for cmd in self.bindings.values() {
            if !out.contains(cmd) {
                out.push(cmd.clone());
            }
        }
        out
    }

    /// Bindings that would get in the way of binding `seq`: the one it
    /// replaces, the ones it would stop (a binding that starts with `seq`
    /// never fires once `seq` is bound, and neither does one `seq` starts
    /// with). Each with its sequence.
    pub fn conflicts(&self, seq: &[String]) -> Vec<(KeySeq, Command)> {
        let mut out: Vec<(KeySeq, Command)> = self
            .bindings
            .iter()
            .filter(|(s, _)| {
                let n = s.len().min(seq.len());
                s[..n] == seq[..n]
            })
            .map(|(s, c)| (s.clone(), c.clone()))
            .collect();
        out.sort_by_key(|(s, _)| s.concat());
        out
    }

    /// What `current` changes from `default`, as config entries
    /// (sequence, command; an empty command unbinds), sorted.
    pub fn overrides(default: &Keymap, current: &Keymap) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for (seq, cmd) in &current.bindings {
            if default.bindings.get(seq) != Some(cmd) {
                out.push((seq_to_string(seq), cmd.describe()));
            }
        }
        for seq in default.bindings.keys() {
            if !current.bindings.contains_key(seq) {
                out.push((seq_to_string(seq), String::new()));
            }
        }
        out.sort();
        out
    }

    /// The shortest key sequence bound to `cmd`, for menus ("gg", "<C-a>").
    pub fn key_for(&self, cmd: &Command) -> Option<String> {
        self.bindings
            .iter()
            .filter(|(_, c)| *c == cmd)
            .map(|(seq, _)| seq.concat())
            .min_by_key(|s| (s.starts_with('<'), s.len(), s.clone()))
    }

    /// All bindings, grouped by command in a stable order, for the help
    /// overlay: (keys joined, command).
    pub fn describe(&self) -> Vec<(String, Command)> {
        let mut by_cmd: Vec<(String, Vec<String>, Command)> = Vec::new();
        let mut seqs: Vec<(&KeySeq, &Command)> = self.bindings.iter().collect();
        seqs.sort_by_key(|(seq, _)| (seq.concat().starts_with('<'), seq.concat()));
        for (seq, cmd) in seqs {
            let name = cmd.describe();
            match by_cmd.iter_mut().find(|(n, _, _)| *n == name) {
                Some((_, keys, _)) => keys.push(seq.concat()),
                None => by_cmd.push((name, vec![seq.concat()], cmd.clone())),
            }
        }
        by_cmd.sort_by(|a, b| a.0.cmp(&b.0));
        by_cmd
            .into_iter()
            .map(|(_, keys, cmd)| (keys.join("  "), cmd))
            .collect()
    }

    fn lookup(&self, seq: &[String]) -> Lookup<'_> {
        // A sequence that is both bound and a prefix waits for more keys.
        if self.prefixes.contains(seq) {
            Lookup::Prefix
        } else if let Some(cmd) = self.bindings.get(seq) {
            Lookup::Exact(cmd)
        } else {
            Lookup::None
        }
    }

    pub fn default_normal() -> Self {
        use Command::*;
        let mut k = Self::default();
        for (seq, cmd) in [
            ("j", ScrollDown(1)),
            ("<Down>", ScrollDown(1)),
            ("k", ScrollUp(1)),
            ("<Up>", ScrollUp(1)),
            ("h", ScrollLeft(1)),
            ("l", ScrollRight(1)),
            ("<C-d>", HalfPageDown(1)),
            ("<C-u>", HalfPageUp(1)),
            ("<C-f>", ScreenDown(1)),
            ("<C-b>", ScreenUp(1)),
            ("<Space>", ScreenDown(1)),
            ("<S-Space>", ScreenUp(1)),
            ("<PageDown>", ScreenDown(1)),
            ("<PageUp>", ScreenUp(1)),
            ("J", NextPage(1)),
            ("<Right>", NextPage(1)),
            ("K", PrevPage(1)),
            ("<Left>", PrevPage(1)),
            ("gg", GotoFirst),
            ("<Home>", GotoFirst),
            ("G", GotoLast),
            ("<End>", GotoLast),
            ("+", ZoomIn(1)),
            ("-", ZoomOut(1)),
            ("=", ZoomReset),
            ("s", FitWidth),
            ("a", FitPage),
            (":", EnterCommandLine(String::new())),
            ("/", EnterSearch(String::new())),
            ("n", SearchNext(1)),
            ("f", Hints(crate::links::HintAction::Follow)),
            ("yf", Hints(crate::links::HintAction::CopyAddress)),
            ("gp", Hints(crate::links::HintAction::Preview)),
            ("<C-o>", JumpBack(1)),
            ("<C-i>", JumpForward(1)),
            ("m", AwaitMark { set: true }),
            ("'", AwaitMark { set: false }),
            ("`", AwaitMark { set: false }),
            ("N", SearchPrev(1)),
            ("<C-t>", ToggleToolbar),
            ("?", ToggleHelp),
            ("<C-F>", ToggleFullscreen),
            ("<C-r>", ToggleRecolor),
            ("<Tab>", ToggleOutline),
            ("r", Reload),
            ("<Esc>", Cancel),
            ("q", Quit),
            ("v", Visual { linewise: false }),
            ("V", Visual { linewise: true }),
            ("gv", WordHints),
            ("u", Undo),
            ("<C-a>", ToggleAnnotations),
            ("X", RedactArea),
            ("Y", CopyArea),
            ("C", PlaceNote),
            ("T", PlaceText),
            ("D", DeleteHints),
            ("gm", OpenMenu),
            ("<F10>", OpenMenu),
            ("gt", NextTab),
            ("gT", PrevTab(1)),
            ("<C-PageDown>", NextTab),
            ("<C-PageUp>", PrevTab(1)),
            ("<C-Tab>", NextTab),
            ("<C-S-Tab>", PrevTab(1)),
        ] {
            k.bind(seq, cmd);
        }
        // Tab n: Cmd+n on macOS, Alt+n elsewhere (like browsers).
        let modifier = if cfg!(target_os = "macos") { "D" } else { "A" };
        for n in 1..=9 {
            k.bind(&format!("<{modifier}-{n}>"), GotoTab(n));
        }
        // Cmd+W closes the tab and Cmd+T opens one, as in every Mac app.
        // Elsewhere Ctrl+W is free and Ctrl+T toggles the toolbar; the
        // config can bind them (`"<C-w>" = "quit"`).
        if cfg!(target_os = "macos") {
            k.bind("<D-w>", Quit);
            k.bind("<D-t>", NewTab);
        }
        // Print: Cmd+P on macOS, Ctrl+P elsewhere.
        k.bind(
            if cfg!(target_os = "macos") {
                "<D-p>"
            } else {
                "<C-p>"
            },
            Print(None),
        );
        k
    }

    /// Visual / visual-line mode.
    pub fn default_visual() -> Self {
        use crate::selection::Motion as M;
        use Command::*;
        let mut k = Self::default();
        for (seq, cmd) in [
            ("h", Move(M::Left, 1)),
            ("<Left>", Move(M::Left, 1)),
            ("l", Move(M::Right, 1)),
            ("<Right>", Move(M::Right, 1)),
            ("j", Move(M::Down, 1)),
            ("<Down>", Move(M::Down, 1)),
            ("k", Move(M::Up, 1)),
            ("<Up>", Move(M::Up, 1)),
            ("w", Move(M::WordForward, 1)),
            ("b", Move(M::WordBackward, 1)),
            ("e", Move(M::WordEnd, 1)),
            ("0", Move(M::LineStart, 1)),
            ("^", Move(M::LineStart, 1)),
            ("$", Move(M::LineEnd, 1)),
            ("}", Move(M::BlockForward, 1)),
            ("{", Move(M::BlockBackward, 1)),
            ("o", SwapEnds),
            ("a", AwaitHighlight),
            ("c", Comment),
            ("x", RedactSelection),
            ("gm", OpenMenu),
            ("<F10>", OpenMenu),
            ("u", Undo),
            ("v", Visual { linewise: false }),
            ("V", Visual { linewise: true }),
            ("y", Yank),
            ("<Copy>", Yank),
            ("<D-c>", Yank),
            ("<D-w>", Quit),
            ("*", SearchSelection),
            ("/", EnterSearch(String::new())),
            ("n", SearchNext(1)),
            ("N", SearchPrev(1)),
            ("<C-d>", HalfPageDown(1)),
            ("<C-u>", HalfPageUp(1)),
            ("<C-f>", ScreenDown(1)),
            ("<C-b>", ScreenUp(1)),
            (":", EnterCommandLine(String::new())),
            ("?", ToggleHelp),
            ("<Esc>", Cancel),
        ] {
            k.bind(seq, cmd);
        }
        k
    }
}

/// Pending count and partial key sequence.
#[derive(Debug, Default)]
pub struct KeyState {
    count: Count,
    pending: KeySeq,
    /// After `m` / `'` / `a`: the next key names a mark or a colour.
    awaiting: Option<(Await, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Await {
    SetMark,
    GotoMark,
    Highlight,
}

impl KeyState {
    /// Feed one key token. Returns a command once a binding is complete.
    pub fn feed(&mut self, key: &str, keymap: &Keymap) -> Option<Command> {
        if let Some((what, _)) = self.awaiting.take() {
            let mut chars = key.chars();
            let Some(c) = chars.next().filter(|_| chars.next().is_none()) else {
                return None; // Esc or a special key cancels
            };
            return Some(match what {
                Await::SetMark => Command::SetMark(c),
                Await::GotoMark => Command::GotoMark(c),
                Await::Highlight if c == 'a' => Command::Highlight(None),
                Await::Highlight => Command::Highlight(Some(c)),
            });
        }
        if self.pending.is_empty() && self.count.feed(key) {
            return None;
        }
        if key == "<Esc>" && self.is_pending() {
            self.reset();
            return None;
        }

        self.pending.push(key.to_owned());
        match keymap.lookup(&self.pending) {
            Lookup::Prefix => None,
            Lookup::Exact(cmd @ (Command::AwaitMark { .. } | Command::AwaitHighlight)) => {
                let what = match cmd {
                    Command::AwaitMark { set: true } => Await::SetMark,
                    Command::AwaitMark { set: false } => Await::GotoMark,
                    _ => Await::Highlight,
                };
                self.awaiting = Some((what, self.pending.concat()));
                self.count.clear();
                self.pending.clear();
                None
            }
            Lookup::Exact(cmd) => {
                let cmd = cmd.clone();
                let count = self.count.take();
                self.pending.clear();
                Some(match count {
                    Some(n) => cmd.with_count(n),
                    None => cmd,
                })
            }
            Lookup::None => {
                self.reset();
                None
            }
        }
    }

    /// The count and keys typed so far, for the status bar ("12", "g").
    pub fn pending_display(&self) -> String {
        let count = self.count.get().map(|n| n.to_string()).unwrap_or_default();
        let mark = self
            .awaiting
            .as_ref()
            .map(|(_, k)| k.as_str())
            .unwrap_or("");
        count + &self.pending.concat() + mark
    }

    pub fn is_pending(&self) -> bool {
        self.count.get().is_some() || !self.pending.is_empty() || self.awaiting.is_some()
    }

    pub fn reset(&mut self) {
        self.count.clear();
        self.pending.clear();
        self.awaiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(state: &mut KeyState, keymap: &Keymap, keys: &[&str]) -> Vec<Command> {
        keys.iter().filter_map(|k| state.feed(k, keymap)).collect()
    }

    #[test]
    fn parses_sequences() {
        assert_eq!(parse_sequence("gg").unwrap(), vec!["g", "g"]);
        assert_eq!(parse_sequence("<C-d>").unwrap(), vec!["<C-d>"]);
        assert_eq!(parse_sequence("<c-S-f>").unwrap(), vec!["<C-F>"]);
        assert_eq!(parse_sequence("<s-space>").unwrap(), vec!["<S-Space>"]);
        assert_eq!(parse_sequence("<space>").unwrap(), vec!["<Space>"]);
        assert_eq!(parse_sequence("m<Tab>").unwrap(), vec!["m", "<Tab>"]);
        assert_eq!(parse_sequence("<C-->").unwrap(), vec!["<C-->"]);
        for spelling in ["<D-,>", "<D-Comma>", "<D-comma>", "<d-COMMA>"] {
            assert_eq!(parse_sequence(spelling).unwrap(), vec!["<D-,>"]);
        }
        assert_eq!(parse_sequence("<D-Minus>").unwrap(), vec!["<D-->"]);
        assert_eq!(parse_sequence("<").unwrap(), vec!["<"]);
        assert_eq!(parse_sequence("<lt>").unwrap(), vec!["<"]);
        assert!(parse_sequence("<X-a>").is_err());
        assert!(parse_sequence("<Bogus>").is_err());
        assert!(parse_sequence("").is_err());
    }

    #[test]
    fn single_keys_and_sequences() {
        let km = Keymap::default_normal();
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["j"]), vec![Command::ScrollDown(1)]);
        assert_eq!(feed_all(&mut st, &km, &["g"]), vec![]);
        assert!(st.is_pending());
        assert_eq!(feed_all(&mut st, &km, &["g"]), vec![Command::GotoFirst]);
        assert!(!st.is_pending());
    }

    #[test]
    fn counts_apply_to_commands() {
        let km = Keymap::default_normal();
        let mut st = KeyState::default();
        assert_eq!(
            feed_all(&mut st, &km, &["5", "j"]),
            vec![Command::ScrollDown(5)]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["1", "2", "G"]),
            vec![Command::GotoPage(12)]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["3", "g", "g"]),
            vec![Command::GotoPage(3)]
        );
    }

    #[test]
    fn marks_take_the_next_key() {
        let km = Keymap::default_normal();
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["m"]), vec![]);
        assert_eq!(st.pending_display(), "m");
        assert_eq!(feed_all(&mut st, &km, &["a"]), vec![Command::SetMark('a')]);
        assert_eq!(
            feed_all(&mut st, &km, &["'", "a"]),
            vec![Command::GotoMark('a')]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["'", "'"]),
            vec![Command::GotoMark('\'')]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["m", "<Esc>", "j"]),
            vec![Command::ScrollDown(1)]
        );
    }

    #[test]
    fn highlight_takes_a_colour_letter() {
        let km = Keymap::default_visual();
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["a"]), vec![]);
        assert_eq!(st.pending_display(), "a");
        assert_eq!(
            feed_all(&mut st, &km, &["g"]),
            vec![Command::Highlight(Some('g'))]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["a", "a"]),
            vec![Command::Highlight(None)]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["a", "<Esc>", "c"]),
            vec![Command::Comment]
        );
    }

    #[test]
    fn unbinding_a_sequence_frees_its_prefix() {
        let mut km = Keymap::default_normal();
        km.unbind(&parse_sequence("gg").unwrap());
        km.bind("g", Command::GotoLast);
        let mut st = KeyState::default();
        assert_eq!(
            feed_all(&mut st, &km, &["g"]),
            vec![],
            "gv still uses the g prefix"
        );
        km.unbind(&parse_sequence("gv").unwrap());
        km.unbind(&parse_sequence("gm").unwrap());
        km.unbind(&parse_sequence("gp").unwrap());
        km.unbind(&parse_sequence("gt").unwrap());
        km.unbind(&parse_sequence("gT").unwrap());
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["g"]), vec![Command::GotoLast]);
    }

    #[test]
    fn tab_keys_take_counts() {
        let km = Keymap::default_normal();
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["g", "t"]), vec![Command::NextTab]);
        assert_eq!(
            feed_all(&mut st, &km, &["3", "g", "t"]),
            vec![Command::GotoTab(3)]
        );
        assert_eq!(
            feed_all(&mut st, &km, &["2", "g", "T"]),
            vec![Command::PrevTab(2)]
        );
    }

    #[test]
    fn default_bindings_survive_being_written() {
        for km in [Keymap::default_normal(), Keymap::default_visual()] {
            for (seq, cmd) in &km.bindings {
                assert_eq!(parse_sequence(&seq_to_string(seq)).as_ref(), Ok(seq));
                assert_eq!(Command::parse(&cmd.describe()).as_ref(), Ok(cmd), "{seq:?}");
            }
        }
    }

    #[test]
    fn overrides_record_changes_from_the_defaults() {
        let default = Keymap::default_normal();
        let mut km = default.clone();
        assert!(Keymap::overrides(&default, &km).is_empty());
        km.unbind(&parse_sequence("q").unwrap());
        km.bind("<C-w>", Command::Quit);
        km.bind("x", Command::ScrollDown(3));
        km.bind("<lt>", Command::ZoomOut(1));
        let o = Keymap::overrides(&default, &km);
        let o: Vec<(&str, &str)> = o.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(
            o,
            vec![
                ("<C-w>", "quit"),
                ("<lt>", "zoom_out"),
                ("q", ""),
                ("x", "scroll_down 3")
            ]
        );
    }

    #[test]
    fn conflicts_include_prefixes_both_ways() {
        let km = Keymap::default_normal();
        let names = |seq: &str| -> Vec<String> {
            km.conflicts(&parse_sequence(seq).unwrap())
                .into_iter()
                .map(|(s, _)| s.concat())
                .collect()
        };
        assert_eq!(names("j"), vec!["j"]);
        assert!(names("g").contains(&"gg".to_owned()));
        assert_eq!(names("jx"), vec!["j"]);
        assert!(names("<C-x>").is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cmd_w_closes_the_tab() {
        for km in [Keymap::default_normal(), Keymap::default_visual()] {
            let mut st = KeyState::default();
            assert_eq!(feed_all(&mut st, &km, &["<D-w>"]), vec![Command::Quit]);
        }
        let mut st = KeyState::default();
        let km = Keymap::default_normal();
        assert_eq!(feed_all(&mut st, &km, &["<D-t>"]), vec![Command::NewTab]);
    }

    #[test]
    fn key_for_prefers_short_plain_keys() {
        let km = Keymap::default_normal();
        assert_eq!(km.key_for(&Command::ScrollDown(1)).as_deref(), Some("j"));
        assert_eq!(km.key_for(&Command::GotoFirst).as_deref(), Some("gg"));
        assert_eq!(
            km.key_for(&Command::ToggleRecolor).as_deref(),
            Some("<C-r>")
        );
        assert_eq!(km.key_for(&Command::Write(None)), None);
    }

    #[test]
    fn describe_groups_keys_by_command() {
        let km = Keymap::default_normal();
        let entries = km.describe();
        let (keys, _) = entries
            .iter()
            .find(|(_, c)| *c == Command::ScrollDown(1))
            .unwrap();
        assert_eq!(keys, "j  <Down>");
    }

    #[test]
    fn unknown_sequence_and_escape_reset() {
        let km = Keymap::default_normal();
        let mut st = KeyState::default();
        assert_eq!(feed_all(&mut st, &km, &["g", "x"]), vec![]);
        assert!(!st.is_pending());
        assert_eq!(feed_all(&mut st, &km, &["j"]), vec![Command::ScrollDown(1)]);

        assert_eq!(feed_all(&mut st, &km, &["4", "<Esc>"]), vec![]);
        assert!(!st.is_pending());
        assert_eq!(feed_all(&mut st, &km, &["<Esc>"]), vec![Command::Cancel]);
    }
}
