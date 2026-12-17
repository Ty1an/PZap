use ntapi::ntexapi::{
    NtQuerySystemInformation, SYSTEM_PROCESS_INFORMATION, SystemProcessInformation,
};
use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    cmp::Reverse,
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Instant,
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Id {
    pub pid: u32,
    created: i64,
}

impl Id {
    pub fn open(self, access: u32) -> Result<OwnedHandle, &'static str> {
        unsafe {
            let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, self.pid);
            if raw.is_null() {
                return Err("Access denied or process exited");
            }
            let handle = OwnedHandle::from_raw_handle(raw);
            let [mut created, mut exit, mut kernel, mut user] = Default::default();
            if GetProcessTimes(raw, &mut created, &mut exit, &mut kernel, &mut user) == 0
                || (i64::from(created.dwHighDateTime) << 32 | i64::from(created.dwLowDateTime))
                    != self.created
            {
                return Err("Process changed or exited");
            }
            Ok(handle)
        }
    }

    pub fn end(self) -> Result<(), &'static str> {
        if self.pid <= 4 || self.pid == std::process::id() {
            return Err("Protected process");
        }
        let handle = self.open(PROCESS_TERMINATE)?;
        let mut critical = 0;
        unsafe {
            if IsProcessCritical(handle.as_raw_handle(), &mut critical) == 0 || critical != 0 {
                return Err("Protected process");
            }
            if TerminateProcess(handle.as_raw_handle(), 1) == 0 {
                return Err("Could not end process");
            }
        }
        Ok(())
    }
}

pub struct Process {
    pub name: String,
    pub memory: usize,
    pub cpu: Option<f64>,
    ticks: i64,
}

#[derive(Default)]
pub struct Processes {
    pub all: HashMap<Id, Process>,
    pub matches: Vec<Id>,
    sampled: Option<Instant>,
    buffer: Vec<u64>,
    matcher: Matcher,
}

impl Processes {
    pub fn refresh(&mut self) -> Result<(), &'static str> {
        // One native snapshot includes working sets and times even for inaccessible processes.
        let mut bytes = 0;
        loop {
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buffer.as_mut_ptr().cast(),
                    (self.buffer.len() * 8) as u32,
                    &mut bytes,
                )
            };
            match status {
                STATUS_INFO_LENGTH_MISMATCH if (bytes as usize) >= self.buffer.len() * 8 => {
                    self.buffer.resize(bytes as usize / 8 + 8192, 0)
                }
                0 => break,
                _ => return Err("Could not read processes"),
            }
        }
        let now = Instant::now();
        let cores = unsafe { GetActiveProcessorCount(u16::MAX) }.max(1);
        let capacity = self
            .sampled
            .replace(now)
            .map(|t| (now - t).as_secs_f64() * 10_000_000.0 * f64::from(cores));
        let mut next = HashMap::with_capacity(self.all.len());
        let mut offset = 0;
        loop {
            // The kernel returns an aligned chain with ImageName pointing into this buffer.
            let row = unsafe {
                &*self
                    .buffer
                    .as_ptr()
                    .cast::<u8>()
                    .add(offset)
                    .cast::<SYSTEM_PROCESS_INFORMATION>()
            };
            let id = Id {
                pid: row.UniqueProcessId as u32,
                created: unsafe { *row.CreateTime.QuadPart() },
            };
            if id.pid != 0 {
                let ticks = unsafe { *row.KernelTime.QuadPart() + *row.UserTime.QuadPart() };
                let previous = self.all.remove(&id);
                let cpu = previous.as_ref().zip(capacity).map(|(old, total)| {
                    ((ticks - old.ticks) as f64 / total * 100.0).clamp(0.0, 100.0)
                });
                let name = if let Some(old) = previous {
                    old.name
                } else if row.ImageName.Length == 0 {
                    format!("Process {}", id.pid)
                } else {
                    String::from_utf16_lossy(unsafe {
                        std::slice::from_raw_parts(
                            row.ImageName.Buffer,
                            row.ImageName.Length as usize / 2,
                        )
                    })
                };
                next.insert(
                    id,
                    Process {
                        name,
                        memory: row.WorkingSetSize,
                        cpu,
                        ticks,
                    },
                );
            }
            if row.NextEntryOffset == 0 {
                break;
            }
            offset += row.NextEntryOffset as usize;
        }
        self.all = next;
        Ok(())
    }

    pub fn filter(&mut self, query: &str, reset: bool) -> Option<Id> {
        let query = query.trim();
        let pattern = Pattern::new(
            query,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let numeric = !query.is_empty() && query.bytes().all(|c| c.is_ascii_digit());
        let mut buf = Vec::new();
        let mut ranked = Vec::new();
        for (&id, p) in &self.all {
            let score = if query.is_empty() {
                Some(0)
            } else if numeric && id.pid.to_string().starts_with(query) {
                Some(if id.pid.to_string() == query {
                    u32::MAX
                } else {
                    u32::MAX - 1
                })
            } else {
                pattern.score(Utf32Str::new(&p.name, &mut buf), &mut self.matcher)
            };
            if let Some(score) = score {
                let cpu = if query.is_empty() {
                    (p.cpu.unwrap_or_default() * 10.0).round() as u32
                } else {
                    0
                };
                ranked.push((id, score, cpu, p.memory));
            }
        }
        if reset {
            self.matches.clear();
        } else {
            // Never shuffle a live list under the user's cursor.
            self.matches.retain(|id| self.all.contains_key(id));
            let existing: std::collections::HashSet<_> = self.matches.iter().copied().collect();
            ranked.retain(|(id, ..)| !existing.contains(id));
        }
        ranked.sort_unstable_by_key(|(id, score, cpu, memory)| {
            (Reverse(*score), Reverse(*cpu), Reverse(*memory), id.pid)
        });
        self.matches.extend(ranked.into_iter().map(|(id, ..)| id));
        // Enter should never treat a partial or stale PID as an exact match.
        self.matches
            .first()
            .copied()
            .filter(|id| reset && !query.is_empty() && (!numeric || id.pid.to_string() == query))
    }
}

#[test]
fn only_exact_pid_searches_auto_select_numeric_results() {
    let mut ps = Processes::default();
    let id = Id {
        pid: 12340,
        created: 1,
    };
    ps.all.insert(
        id,
        Process {
            name: "app64.exe".into(),
            memory: 0,
            cpu: None,
            ticks: 0,
        },
    );
    for query in ["", "1234", "64"] {
        assert_eq!(ps.filter(query, true), None);
        assert_eq!(ps.matches, [id]);
    }
    assert_eq!(ps.filter("12340", true), Some(id));
    assert_eq!(ps.filter("app", true), Some(id));
}

#[test]
fn search_and_end_only_the_selected_instance() {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let mut child = Command::new("ping.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-n", "10", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut ps = Processes::default();
    ps.refresh().unwrap();
    ps.filter(&child.id().to_string(), true);
    let target = ps.matches[0];
    assert_eq!(target.pid, child.id());
    ps.filter("PnG", true);
    assert!(ps.matches.contains(&target));
    assert!(
        Id {
            created: target.created + 1,
            ..target
        }
        .end()
        .is_err()
    );
    assert!(child.try_wait().unwrap().is_none());
    ps.refresh().unwrap();
    assert!(ps.all[&target].cpu.is_some());
    // Keep the ranking check independent of the machine's live CPU load.
    for (&id, row) in &mut ps.all {
        row.cpu = Some(if id == target { 20.0 } else { 5.0 });
    }
    ps.filter("", true);
    assert_eq!(ps.matches[0], target);
    assert!(
        ps.matches
            .iter()
            .find(|id| id.pid == std::process::id())
            .unwrap()
            .end()
            .is_err()
    );
    target.end().unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
}
