use std::{env, fs, io, path::PathBuf, process::Command};

const LIBRARY: &str = "shortcuts.txt";
const HISTORY: &str = "app-choices.tsv";
const EXAMPLES: &str = "# One item per line. Save and reopen PZap to reload.\r\n\
# link docs = https://example.org\r\n\
# link display = ms-settings:display\r\n\
# link lookup = https://example.org/search?q={query}\r\n\
# alias vol = volume\r\n\
# hotkey Ctrl+Alt+F = Search files\r\n\
# snippet reply = Thank you! Today is {date}.\r\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Link,
    Snippet,
    Alias,
    Hotkey,
}

#[derive(PartialEq)]
pub struct Entry {
    pub name: String,
    pub value: String,
    pub kind: Kind,
}

pub fn encode_query(argument: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for b in argument.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            encoded.push(b as char);
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}
impl Entry {
    pub fn url(&self, argument: &str) -> String {
        self.value.replace("{query}", &encode_query(argument))
    }
}

pub fn append_note(text: &str) -> io::Result<()> {
    use io::Write;
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("notes.txt"))?;
    writeln!(file, "{text}\r")
}

fn directory() -> io::Result<PathBuf> {
    env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("PZap"))
        .ok_or_else(|| io::Error::other("Missing local app data folder"))
}

pub fn edit(notes: bool) -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join(if notes { "notes.txt" } else { LIBRARY });
    match fs::File::create_new(&path) {
        Ok(mut file) => {
            use io::Write;
            if !notes {
                file.write_all(EXAMPLES.as_bytes())?;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let notepad =
        PathBuf::from(env::var_os("SystemRoot").unwrap_or_default()).join("System32/notepad.exe");
    Command::new(notepad).arg(path).spawn()?;
    Ok(())
}

pub fn load() -> Vec<Entry> {
    let Ok(text) = directory().and_then(|dir| fs::read_to_string(dir.join(LIBRARY))) else {
        return vec![];
    };
    text.lines().filter_map(parse).collect()
}

// A rolling window lets older preferences expire without timestamps or a database.
#[derive(Default)]
pub struct Choices(Vec<(String, String)>);

impl Choices {
    const LIMIT: usize = 128;

    pub fn load() -> Self {
        let mut choices = Self::default();
        if let Ok(text) = directory().and_then(|dir| fs::read_to_string(dir.join(HISTORY))) {
            for line in text.lines() {
                if let Some((query, name)) = line.split_once('\t') {
                    choices.record(query, name);
                }
            }
        }
        choices
    }

    pub fn record(&mut self, query: &str, name: &str) {
        if query.is_empty()
            || query.len() > 64
            || query.contains(char::is_control)
            || name.contains(char::is_control)
        {
            return;
        }
        if self.0.len() == Self::LIMIT {
            self.0.remove(0);
        }
        self.0.push((query.into(), name.into()));
    }

    pub fn counts(&self, query: &str) -> std::collections::HashMap<&str, usize> {
        let mut counts = std::collections::HashMap::new();
        for (q, name) in &self.0 {
            if q == query {
                *counts.entry(name.as_str()).or_default() += 1;
            }
        }
        counts
    }

    pub fn recency(&self) -> std::collections::HashMap<&str, usize> {
        let mut recent = std::collections::HashMap::with_capacity(self.0.len());
        for (rank, (_, name)) in self.0.iter().rev().enumerate() {
            recent.entry(name.as_str()).or_insert(rank);
        }
        recent
    }

    pub fn save(&self) -> io::Result<()> {
        let dir = directory()?;
        fs::create_dir_all(&dir)?;
        let mut text = String::new();
        for (q, name) in &self.0 {
            text.push_str(&format!("{q}\t{name}\n"));
        }
        fs::write(dir.join(HISTORY), text)
    }
}

pub fn pins() -> Vec<String> {
    directory()
        .and_then(|dir| fs::read_to_string(dir.join("pins.txt")))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

pub fn save_pins(names: &[String]) -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("pins.txt"), names.join("\n"))
}

pub fn parse(line: &str) -> Option<Entry> {
    let (key, value) = line.trim().split_once('=')?;
    let (kind, name) = key.split_once(' ')?;
    let name = name.trim();
    let value = value.trim();
    if name.is_empty() || value.is_empty() {
        return None;
    }
    let kind = match kind {
        "link"
            if value.starts_with("https://")
                || value.starts_with("http://")
                || value.starts_with("ms-settings:") =>
        {
            Kind::Link
        }
        "snippet" => Kind::Snippet,
        "alias" => Kind::Alias,
        "hotkey" => Kind::Hotkey,
        _ => return None,
    };
    Some(Entry {
        name: name.into(),
        value: value.into(),
        kind,
    })
}

#[test]
fn shortcut_syntax() {
    assert!(parse("link docs = file:///test").is_none());
    assert_eq!(
        parse("link docs = https://example.org?q={query}")
            .unwrap()
            .url("a & b"),
        "https://example.org?q=a%20%26%20b"
    );
    assert_eq!(
        parse("link display = ms-settings:display").unwrap().kind,
        Kind::Link
    );
    assert!(parse("link evil = javascript:run()").is_none());
    assert_eq!(parse("snippet test = a=b").unwrap().value, "a=b");
    assert!(EXAMPLES.lines().all(|line| parse(line).is_none()));
}
