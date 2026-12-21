use crate::{apps::Index, desktop::Layout, library::Kind};
use chrono::{Months, NaiveDate};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime, UI::Input::KeyboardAndMouse::*,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Zap,
    Calendar,
    Volume,
    System(&'static str),
    WindowsKey(u16),
    FileSearch,
    Browse(&'static str),
    Symbol(&'static str),
    Clip(usize),
    Arrange(Layout),
    Focus(u32),
    Note,
    Shortcut,
    Notes,
    EditLibrary,
    ResetRanking,
    Saved(usize),
    Refresh,
    Copy,
    Open(usize),
}

#[derive(PartialEq)]
pub struct Hit {
    pub title: String,
    pub kind: &'static str,
    pub action: Action,
}

#[derive(Default)]
pub struct Launcher {
    pub index: Index,
    pub library: Vec<crate::library::Entry>,
    pub history: Option<crate::clipboard::History>,
    pub argument: String,
    pub file_query: String,
    pub query: String,
    pub choices: crate::library::Choices,
    pub pins: Vec<String>,
    pub hits: Vec<Hit>,
    matcher: Matcher,
}

use Action::*;
const COMMANDS: &[(Action, &str, &str)] = &[
    (
        FileSearch,
        "Search files",
        "files folders images pictures downloads browse sf",
    ),
    (Zap, "Zap processes", "kill end task terminate close quit"),
    (Calendar, "Calendar", "month agenda"),
    (
        Volume,
        "Volume",
        "mixer audio sound app apps individual levels loudness control mute adjust per",
    ),
    (
        System("ms-settings:sound"),
        "Sound output devices",
        "audio speakers headphones playback default switch",
    ),
    (System("ms-settings:"), "Windows Settings", "preferences"),
    (
        System("ms-settings:sound-defaultinputproperties"),
        "Microphone settings",
        "microphone input",
    ),
    (Shortcut, "Change PZap shortcut", "hotkey shortcut keybind"),
    (
        Browse("clipboard "),
        "Clipboard history",
        "clipboard paste clips",
    ),
    (
        Browse("emoji "),
        "Emoji and symbols",
        "emoji symbols smileys",
    ),
    (
        Browse("snippets "),
        "Search snippets",
        "snippet snippets text templates",
    ),
    (
        Browse("links "),
        "Search quicklinks",
        "quicklinks links bookmarks",
    ),
    (Focus(25), "Focus for 25 minutes", "focus timer pomodoro"),
    (Focus(0), "Stop focus timer", "cancel focus"),
    (Arrange(Layout::Left), "Left half", "window snap tile left"),
    (
        Arrange(Layout::Right),
        "Right half",
        "window snap tile right",
    ),
    (Arrange(Layout::Center), "Center window", "window centre"),
    (Arrange(Layout::Maximize), "Maximize window", "window fill"),
    (Arrange(Layout::Restore), "Restore window", "window restore"),
    (WindowsKey(VK_V), "Windows clipboard panel", "win v"),
    (
        WindowsKey(VK_OEM_PERIOD),
        "Windows emoji panel",
        "win period",
    ),
    (
        System("ms-screenclip:"),
        "Capture screenshot",
        "screenshot snip",
    ),
    (Notes, "Open notes", "note scratchpad"),
    (
        EditLibrary,
        "Edit quicklinks and snippets",
        "links quicklinks snippets aliases hotkeys shortcuts edit",
    ),
    (WindowsKey(VK_TAB), "Switch windows", "windows tasks"),
    (WindowsKey(VK_R), "Run dialog", "run"),
    (
        System("ms-settings:display"),
        "Display settings",
        "monitor display",
    ),
    (
        System("ms-settings:bluetooth"),
        "Bluetooth settings",
        "bluetooth",
    ),
    (
        System("ms-settings:network-wifi"),
        "Wi-Fi settings",
        "wifi network",
    ),
    (
        System("ms-settings:quiethours"),
        "Focus settings",
        "focus notifications",
    ),
    (Refresh, "Refresh apps", "rescan reload"),
    (ResetRanking, "Reset learned app rankings", "forget history"),
];

fn command_matches(query: &str, title: &str, aliases: &str) -> bool {
    let title = title.to_lowercase();
    // Each term can match a different synonym, in any order.
    query.split_whitespace().all(|term| {
        title
            .split_whitespace()
            .chain(aliases.split_whitespace())
            .any(|word| {
                if word.starts_with(term) {
                    return true;
                }
                if term.len() < 3 {
                    return false;
                }
                let mut chars = word.chars();
                term.chars().all(|c| chars.any(|v| v == c))
            })
    })
}

struct Deadline(Instant);

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

fn calculate(input: &str) -> Option<String> {
    let input = input.strip_prefix('=').unwrap_or(input).trim();
    let input = input
        .strip_prefix("what is ")
        .or_else(|| input.strip_prefix("convert "))
        .unwrap_or(input)
        .trim_end_matches('?');
    if !input.contains(|c: char| c.is_ascii_digit()) && !input.contains("pi") {
        return None;
    }
    // A leading currency sign applies to the entire arithmetic expression.
    let currency = input
        .chars()
        .next()
        .filter(|c| matches!(c, '$' | '€' | '£' | '¥'));
    let input = currency.map_or(input, |c| &input[c.len_utf8()..]);
    // Accept a typed x between operands without rewriting words like "max".
    let mut expr = String::with_capacity(input.len());
    for (i, ch) in input.char_indices() {
        expr.push(match ch {
            '×' => '*',
            '÷' => '/',
            '−' => '-',
            'x' | 'X'
                if input[..i]
                    .trim_end()
                    .ends_with(|c: char| c.is_ascii_digit() || c == ')')
                    && input[i + 1..].trim_start().starts_with(|c: char| {
                        c.is_ascii_digit() || matches!(c, '(' | '.' | '-')
                    }) =>
            {
                '*'
            }
            _ => ch,
        });
    }
    let deadline = Deadline(Instant::now() + Duration::from_millis(30));
    let result =
        fend_core::evaluate_preview_with_interrupt(&expr, &fend_core::Context::new(), &deadline);
    let value = result.get_main_result();
    if value.is_empty() {
        return None;
    }
    Some(match currency {
        Some(c)
            if value
                .chars()
                .all(|v| v.is_ascii_digit() || matches!(v, '.' | '-' | ',')) =>
        {
            format!("{c}{value}")
        }
        Some(_) => return None,
        None => value.to_owned(),
    })
}

fn now() -> SYSTEMTIME {
    let mut time = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut time);
    }
    time
}

pub fn local_time() -> String {
    let t = now();
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

pub fn today() -> NaiveDate {
    let t = now();
    NaiveDate::from_ymd_opt(t.wYear as i32, t.wMonth as u32, t.wDay as u32).unwrap()
}

pub fn shift_month(date: NaiveDate, forward: bool) -> NaiveDate {
    let month = Months::new(1);
    if forward {
        date.checked_add_months(month)
    } else {
        date.checked_sub_months(month)
    }
    .unwrap_or(date)
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Match {
    Direct,
    Exact,
    Learned(std::cmp::Reverse<usize>),
    Prefix(usize),
    Word,
    Contains,
    Related,
    Fuzzy(std::cmp::Reverse<u32>),
}

fn relevance(query: &str, hit: &Hit, score: u32, uses: usize) -> Match {
    let title = hit.title.to_lowercase();
    if hit.action == Copy
        || (hit.action == FileSearch && matches!(query, "files" | "sf"))
        || (hit.action == Focus(25) && query == "focus")
        || (hit.action == Zap && matches!(query, "zap" | "kill"))
    {
        Match::Direct
    } else if title == query {
        Match::Exact
    } else if uses >= 2 {
        Match::Learned(std::cmp::Reverse(uses))
    } else if title.starts_with(query) {
        Match::Prefix(title.chars().count())
    } else if title.split_whitespace().any(|word| word.starts_with(query)) {
        Match::Word
    } else if title.contains(query) {
        Match::Contains
    } else if matches!(hit.action, Open(_)) {
        Match::Fuzzy(std::cmp::Reverse(score))
    } else {
        Match::Related
    }
}

fn symbols(query: &str, pins: &[String]) -> Vec<Hit> {
    let mut matches = Vec::new();
    let extras = [
        ("→", "right arrow"),
        ("←", "left arrow"),
        ("±", "plus minus"),
        ("°", "degree"),
        ("✓", "check mark"),
        ("∞", "infinity"),
        ("π", "pi"),
        ("×", "multiply"),
        ("÷", "divide"),
        ("—", "em dash"),
        ("•", "bullet"),
        ("€", "euro"),
        ("£", "pound"),
    ];
    let emoji = emojis::iter().map(|e| (e.as_str(), e.name(), e.shortcode().unwrap_or("")));
    for (glyph, name, code) in extras.map(|(g, n)| (g, n, "")).into_iter().chain(emoji) {
        let lower = name.to_lowercase();
        if query
            .split_whitespace()
            .all(|term| lower.contains(term) || code.contains(term) || glyph == term)
        {
            let pinned = pins.iter().any(|pin| pin == glyph);
            let score = (
                !pinned,
                !query.is_empty() && lower != query && code != query,
                !lower.starts_with(query),
            );
            matches.push((
                score,
                Hit {
                    title: name.into(),
                    kind: if pinned { "Pinned" } else { "Symbol" },
                    action: Symbol(glyph),
                },
            ));
        }
    }
    matches.sort_by_key(|(score, _)| *score);
    matches.into_iter().take(150).map(|(_, h)| h).collect()
}

impl Launcher {
    // Open(i) is relative to one scan. Remap by Shell identity so a new
    // match inserted above the cursor cannot silently change what Enter opens.
    pub fn refresh_index(&mut self, next: Index, query: &str, selected: usize) -> Option<usize> {
        let old = std::mem::replace(&mut self.index, next);
        let was_empty = self.hits.is_empty();
        let previous = self.hits.get(selected).map(|hit| hit.action);
        self.search(query);
        match previous {
            Some(Open(i)) => {
                let id = &old.list()[i].id;
                self.hits
                    .iter()
                    .position(|hit| matches!(hit.action, Open(j) if self.index.list()[j].id == *id))
            }
            Some(action) => self.hits.iter().position(|hit| hit.action == action),
            None if was_empty => self.hits.first().map(|_| 0),
            None => None,
        }
    }

    pub fn clear_results(&mut self) {
        self.hits.clear();
        self.history = None;
        self.query.clear();
        self.argument.clear();
        self.file_query.clear();
    }

    pub fn toggle_pin(&mut self, index: usize) -> std::io::Result<()> {
        let Some(hit) = self.hits.get(index) else {
            return Ok(());
        };
        if !matches!(hit.action, Open(_) | Symbol(_)) {
            return Ok(());
        }
        let key = if let Symbol(glyph) = hit.action {
            glyph
        } else {
            &hit.title
        };
        let mut pins = self.pins.clone();
        if let Some(i) = pins.iter().position(|title| title == key) {
            pins.remove(i);
        } else {
            pins.insert(0, key.to_owned());
        }
        crate::library::save_pins(&pins)?;
        self.pins = pins;
        Ok(())
    }

    pub fn search(&mut self, text: &str) {
        self.hits.clear();
        self.file_query.clear();
        self.argument.clear();
        let text = text.trim_start();
        let alias = self
            .library
            .iter()
            .find(|e| e.kind == Kind::Alias && e.name.eq_ignore_ascii_case(text));
        let text = alias.map_or(text, |e| e.value.as_str());
        let lower = text.to_lowercase();
        if !lower.starts_with("clipboard ") {
            self.history = None;
        }
        let text = text.trim_end();
        let commands = text.starts_with('>');
        let q = lower.trim_end().trim_start_matches('>').trim_start();
        self.query.clear();
        self.query.push_str(q);
        if let Some(term) = lower
            .strip_prefix("emoji ")
            .or_else(|| lower.strip_prefix("symbol "))
            .or_else(|| lower.strip_prefix(':'))
        {
            let term = term.trim().trim_matches(':');
            self.hits = symbols(if term == "and symbols" { "" } else { term }, &self.pins);
            return;
        }
        if let Some(term) = lower.strip_prefix("clipboard ") {
            return self.clipboard_results(term);
        }
        if let Some(term) = lower
            .strip_prefix("snippets ")
            .or_else(|| lower.strip_prefix('!'))
        {
            return self.saved_results(term, Kind::Snippet);
        }
        if let Some(term) = lower.strip_prefix("links ") {
            return self.saved_results(term, Kind::Link);
        }
        let mut add = |title: String, kind, action| {
            self.hits.push(Hit {
                title,
                kind,
                action,
            })
        };
        if let Some(duration) = q.strip_prefix("focus ")
            && let Ok(minutes @ 1..=1440) = duration.trim_end_matches(" min").parse::<u32>()
        {
            add(format!("Focus for {minutes} min"), "Timer", Focus(minutes));
            return;
        }
        if q.starts_with("note ") {
            self.argument = text[5..].trim().to_owned();
            add(format!("Add to notes · {}", self.argument), "Notes", Note);
            return;
        }
        if !commands && let Some(result) = calculate(text) {
            add(result, "Result", Copy);
        }
        if !commands && q.starts_with("files ") {
            self.file_query.push_str(text[6..].trim());
            add(
                format!("Search files for “{}”", self.file_query),
                "Files",
                FileSearch,
            );
            return;
        }
        match q {
            "date" | "today" => add(today().to_string(), "Date", Copy),
            "time" | "now" => add(local_time(), "Local time", Copy),
            _ => {}
        }
        // The first four commands are pinned on the home screen.
        let visible = if q.is_empty() && !commands {
            &COMMANDS[..4]
        } else {
            COMMANDS
        };
        for &(action, title, aliases) in visible {
            if command_matches(q, title, aliases) {
                add(title.into(), "Command", action);
            }
        }
        if !commands && !q.is_empty() {
            for (i, entry) in self.library.iter().enumerate() {
                if !matches!(entry.kind, Kind::Link | Kind::Snippet) {
                    continue;
                }
                if entry.kind == Kind::Link
                    && entry.value.contains("{query}")
                    && q.starts_with(&format!("{} ", entry.name.to_lowercase()))
                {
                    self.argument = text
                        .split_whitespace()
                        .skip(entry.name.split_whitespace().count())
                        .collect::<Vec<_>>()
                        .join(" ");
                    self.hits.clear();
                    self.hits.push(Hit {
                        title: format!("{} · {}", entry.name, self.argument),
                        kind: "Quicklink",
                        action: Saved(i),
                    });
                    return;
                }
                if entry.name.to_lowercase().starts_with(q) {
                    add(
                        entry.name.clone(),
                        if entry.kind == Kind::Link {
                            "Quicklink"
                        } else {
                            "Snippet"
                        },
                        Saved(i),
                    );
                }
            }
        }
        self.rank_results(q, commands);
    }

    fn clipboard_results(&mut self, term: &str) {
        if let Some(history) = &self.history {
            let Some(clips) = history.get() else { return };
            let term = if term == "history" { "" } else { term.trim() };
            for (i, clip) in clips.iter().enumerate() {
                if clip.label.to_lowercase().contains(term) {
                    self.hits.push(Hit {
                        title: clip.label.clone(),
                        kind: "Clipboard",
                        action: Clip(i),
                    });
                }
            }
            if !clips.is_empty() {
                return;
            }
        }
        self.hits.push(Hit {
            title: "Open Windows clipboard history".into(),
            kind: "Win + V",
            action: WindowsKey(VK_V),
        });
    }

    fn saved_results(&mut self, term: &str, kind: Kind) {
        let term = term.trim();
        for (i, entry) in self.library.iter().enumerate() {
            if entry.kind == kind && entry.name.to_lowercase().contains(term) {
                self.hits.push(Hit {
                    title: entry.name.clone(),
                    kind: if kind == Kind::Link {
                        "Quicklink"
                    } else {
                        "Snippet"
                    },
                    action: Saved(i),
                });
            }
        }
        self.hits
            .sort_by_key(|h| !h.title.eq_ignore_ascii_case(term));
        self.hits.push(Hit {
            title: "Edit quicklinks and snippets".into(),
            kind: "Settings",
            action: EditLibrary,
        });
    }

    fn rank_results(&mut self, q: &str, commands: bool) {
        let programs = if commands { &[][..] } else { self.index.list() };
        if q.is_empty() {
            // Compute each history rank once instead of searching the rolling
            // history twice per app on every open.
            let recent = self.choices.recency();
            self.hits.reserve(programs.len());
            let mut order = Vec::with_capacity(programs.len());
            for (i, program) in programs.iter().enumerate() {
                let (kind, rank) =
                    if let Some(pin) = self.pins.iter().position(|p| p == &program.name) {
                        ("Pinned", (0, pin))
                    } else if let Some(&rank) = recent.get(program.name.as_str()) {
                        ("Recent", (2, rank))
                    } else {
                        ("Application", (3, 0))
                    };
                order.push(rank);
                self.hits.push(Hit {
                    title: program.name.clone(),
                    kind,
                    action: Open(i),
                });
            }
            self.hits.sort_by_key(|hit| match hit.action {
                Open(i) => order[i],
                _ => (1, 0),
            });
        } else {
            let pattern = Pattern::new(
                q,
                CaseMatching::Ignore,
                Normalization::Smart,
                AtomKind::Fuzzy,
            );
            let mut buf = Vec::new();
            let mut scores = vec![0; programs.len()];
            for (i, program) in programs.iter().enumerate() {
                if let Some(score) =
                    pattern.score(Utf32Str::new(&program.name, &mut buf), &mut self.matcher)
                {
                    scores[i] = score;
                    let kind = if self.pins.contains(&program.name) {
                        "Pinned"
                    } else {
                        "Application"
                    };
                    self.hits.push(Hit {
                        title: program.name.clone(),
                        kind,
                        action: Open(i),
                    });
                }
            }
            let counts = self.choices.counts(q);
            self.hits.sort_by_cached_key(|hit| {
                if let Open(i) = hit.action {
                    let uses = counts.get(hit.title.as_str()).copied().unwrap_or_default();
                    relevance(q, hit, scores[i], uses)
                } else {
                    relevance(q, hit, 0, 0)
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshed_search_keeps_the_selected_app_or_clears_a_removed_one() {
        fn index(entries: &[(&str, u8)]) -> Index {
            let index = Index::default();
            let programs = entries
                .iter()
                .map(|&(name, id)| crate::apps::Program {
                    name: name.into(),
                    id: vec![id],
                    ..Default::default()
                })
                .collect();
            index.programs.set(programs).ok().unwrap();
            index
        }
        let mut home = Launcher::default();
        let first = home.refresh_index(index(&[("Quokka Studio", 1)]), "quokka", usize::MAX);
        assert_eq!(first, Some(0));
        let next = home.refresh_index(index(&[("Quokka", 2), ("Quokka Studio", 1)]), "quokka", 0);
        assert_eq!(home.query, "quokka");
        assert_eq!(home.hits[0].title, "Quokka");
        assert_eq!(next, Some(1));
        assert_eq!(
            home.refresh_index(index(&[("Quokka", 2)]), "quokka", 1),
            None
        );
        assert_eq!(home.hits.len(), 1);
        assert_eq!(
            home.refresh_index(index(&[("Quokka", 2)]), "quokka", usize::MAX),
            None
        );
    }

    #[test]
    fn home_keeps_pins_commands_recent_and_alphabetical_apps_in_order() {
        let mut home = Launcher::default();
        let _ = home.index.programs.set(
            ["Alpha", "Beta", "Delta", "Echo", "Foxtrot"]
                .into_iter()
                .map(|name| crate::apps::Program {
                    name: name.into(),
                    ..Default::default()
                })
                .collect(),
        );
        home.pins.push("Delta".into());
        for name in ["Echo", "Beta", "Echo"] {
            home.choices.record("q", name);
        }
        home.search("");
        assert_eq!(home.hits[0].kind, "Pinned");
        assert!(home.hits[1..5].iter().all(|hit| hit.kind == "Command"));
        assert_eq!(
            home.hits[5..]
                .iter()
                .map(|h| h.title.as_str())
                .collect::<Vec<_>>(),
            ["Echo", "Beta", "Alpha", "Foxtrot"]
        );
        home.search(">");
        assert!(home.hits.iter().all(|hit| !matches!(hit.action, Open(_))));
    }

    #[test]
    fn commands_and_app_search() {
        let mut launcher = Launcher::default();
        launcher
            .index
            .programs
            .set(vec![crate::apps::Program {
                name: "Notepad".into(),
                ..Default::default()
            }])
            .ok()
            .unwrap();
        for (query, action) in [
            ("ZAP", Action::Zap),
            ("kill", Action::Zap),
            ("calendar", Action::Calendar),
            ("ntpd", Action::Open(0)),
            ("time", Action::Copy),
        ] {
            launcher.search(query);
            assert_eq!(launcher.hits[0].action, action);
        }
        launcher.search("no-match-here");
        assert!(launcher.hits.is_empty());
    }
    #[test]
    fn file_explorer_is_only_an_app() {
        let mut launcher = Launcher::default();
        launcher
            .index
            .programs
            .set(vec![crate::apps::Program {
                name: "File Explorer".into(),
                ..Default::default()
            }])
            .ok()
            .unwrap();
        for query in ["File Explorer", "explorer", "file exploer", "file"] {
            launcher.search(query);
            assert_eq!(launcher.hits[0].action, Open(0), "{query}");
            assert_eq!(
                launcher
                    .hits
                    .iter()
                    .filter(|h| h.title == "File Explorer")
                    .count(),
                1
            );
        }
        for query in ["files", "sf", "search files", "files report"] {
            launcher.search(query);
            assert_eq!(launcher.hits[0].action, FileSearch, "{query}");
        }
    }

    #[test]
    fn names_outrank_loose_command_matches() {
        let mut launcher = Launcher::default();
        let apps = [
            "Classic Editor",
            "Claude",
            "Cloud Atlas",
            "Calendar Maker",
            "Notes",
            "Kill Switch",
        ];
        launcher
            .index
            .programs
            .set(
                apps.into_iter()
                    .map(|name| crate::apps::Program {
                        name: name.into(),
                        ..Default::default()
                    })
                    .collect(),
            )
            .ok()
            .unwrap();
        for (query, expected) in [
            ("cla", Open(1)),
            ("CLAU", Open(1)),
            ("classic", Open(0)),
            ("notes", Open(4)),
            ("calendar", Calendar),
            ("kill", Zap),
            ("sound mixer", Volume),
            (">cla", Calendar),
        ] {
            launcher.search(query);
            assert_eq!(launcher.hits[0].action, expected, "{query}");
        }
        launcher.search("");
        assert_eq!(launcher.hits[0].action, FileSearch);
    }

    #[test]
    fn repeated_choices_promote_only_the_matching_query() {
        let mut launcher = Launcher::default();
        let apps = ["Chrome", "ChatGPT", "Chat"];
        launcher
            .index
            .programs
            .set(
                apps.into_iter()
                    .map(|name| crate::apps::Program {
                        name: name.into(),
                        ..Default::default()
                    })
                    .collect(),
            )
            .ok()
            .unwrap();
        launcher.choices.record("ch", "ChatGPT");
        launcher.search("ch");
        assert_eq!(launcher.hits[0].title, "Chat");
        launcher.choices.record("ch", "ChatGPT");
        launcher.search("CH");
        assert_eq!(launcher.hits[0].title, "ChatGPT");
        launcher.search("cha");
        assert_eq!(launcher.hits[0].title, "Chat");
        for _ in 0..3 {
            launcher.choices.record("ch", "Chrome");
            launcher.choices.record("chat", "ChatGPT");
        }
        launcher.search("ch");
        assert_eq!(launcher.hits[0].title, "Chrome");
        launcher.search("chat");
        assert_eq!(launcher.hits[0].title, "Chat");
    }

    #[test]
    fn arithmetic_and_conversions() {
        for (input, expected) in [
            ("2x2", "4"),
            ("2/5", "0.4"),
            ("2+9", "11"),
            ("2 X (3+4)", "14"),
            ("6×2÷3", "4"),
            ("€120 x 4 - 28", "€452"),
            ("what is 15% of 80?", "12"),
            ("convert 12 cm to mm", "120 mm"),
        ] {
            assert_eq!(calculate(input).as_deref(), Some(expected), "{input}");
        }
        assert_eq!(calculate("= (24 + 6) * 3").as_deref(), Some("90"));
        assert_eq!(calculate("2 + 3 * 4").as_deref(), Some("14"));
        assert_eq!(calculate("1 km to m").as_deref(), Some("1000 m"));
        assert!(calculate("2+").is_none());
    }
    #[test]
    fn search_related_terms_in_any_order() {
        let mut launcher = Launcher::default();
        for q in [
            "sound mixer",
            "MIXER audio",
            "app volume",
            "vlm",
            "audio levels",
        ] {
            launcher.search(q);
            assert_eq!(launcher.hits[0].title, "Volume", "{q}");
        }
        launcher.search("audio output");
        assert_eq!(launcher.hits[0].action, System("ms-settings:sound"));
        launcher.search("files annual report");
        assert_eq!(launcher.file_query, "annual report");
        launcher.search("calc");
        assert!(launcher.hits.is_empty());
    }
    #[test]
    fn launcher_shortcuts_and_tools() {
        let mut home = Launcher {
            library: [
                "snippet stamp = hello",
                "alias vol = volume",
                "link web = https://example.org?q={query}",
                "alias yay = emoji tada",
            ]
            .into_iter()
            .filter_map(crate::library::parse)
            .collect(),
            ..Default::default()
        };
        for (query, expected) in [
            ("vol", Volume),
            ("!stamp", Saved(0)),
            ("web Test & Case", Saved(2)),
            ("yay", Symbol("🎉")),
            (":rocket", Symbol("🚀")),
            ("symbol infinity", Symbol("∞")),
            ("clipboard", Browse("clipboard ")),
            ("emoji", Browse("emoji ")),
            ("snippets", Browse("snippets ")),
            ("quicklinks", Browse("links ")),
            ("focus", Focus(25)),
            ("focus 5", Focus(5)),
            ("left half", Arrange(Layout::Left)),
            ("note Hello", Note),
        ] {
            home.search(query);
            assert_eq!(home.hits[0].action, expected, "{query}");
            if query.starts_with("web ") {
                assert_eq!(home.argument, "Test & Case");
            }
        }
        home.pins.push("🚀".into());
        home.search("emoji ");
        assert_eq!(home.hits[0].action, Symbol("🚀"));
        home.history = Some(crate::clipboard::History::default());
        home.search("clipboard ");
        assert!(home.hits.is_empty());
        home.history.as_ref().unwrap().set(Vec::new()).ok().unwrap();
        home.search("clipboard ");
        assert_eq!(home.hits[0].action, WindowsKey(VK_V));
        home.search("");
        assert!(home.history.is_none());
    }

    #[test]
    fn leap_year_month_navigation() {
        let jan = NaiveDate::from_ymd_opt(2024, 1, 31).unwrap();
        assert_eq!(shift_month(jan, true).to_string(), "2024-02-29");
    }
}
