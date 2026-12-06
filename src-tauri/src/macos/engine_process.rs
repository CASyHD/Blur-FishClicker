//! macOS foreground-app / process-list backend (NSWorkspace). Mirrors the public API
//! of the Windows `engine/process.rs`; the process-list verdict and the
//! "unidentified foreground" grace logic are copied from it so both platforms decide
//! identically.
//!
//! NOTE: derived from `engine/process.rs`. Re-sync the verbatim sections
//! (`ForegroundCache`, `process_list_verdict`) when the Windows file changes.

use super::ClickerConfig;
use base64::Engine;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::error::poisoned_inner;
use crate::macos::input::{VK_LWIN, VK_RWIN, VK_TAB};

const PROCESS_DISPLAY_TITLE_MAX_CHARS: usize = 35;
const FOREGROUND_CACHE_TTL: Duration = Duration::from_millis(1000);
const FOREGROUND_UNKNOWN_GRACE: Duration = Duration::from_millis(250);

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub name: String,
    pub display_name: String,
    pub pid: u32,
    pub icon_base64: Option<String>,
}

fn icon_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Lower-cases and strips a `.exe` / `.app` suffix so a Windows-saved list entry
/// (`RTSS.exe`) and a macOS bundle name (`Safari.app`) compare the same way.
pub fn normalize_process_name(name: &str) -> String {
    name.trim()
        .to_ascii_lowercase()
        .trim_end_matches(".exe")
        .trim_end_matches(".app")
        .to_string()
}

fn executable_name(app: &NSRunningApplication) -> Option<String> {
    let path = app.executableURL()?.path()?.to_string();
    Path::new(&path)
        .file_name()
        .map(|name| normalize_process_name(&name.to_string_lossy()))
}

fn display_name(app: &NSRunningApplication, fallback: &str) -> String {
    let value = app
        .localizedName()
        .map(|name| name.to_string())
        .unwrap_or_else(|| fallback.to_string());
    match value.char_indices().nth(PROCESS_DISPLAY_TITLE_MAX_CHARS) {
        Some((index, _)) => value[..index].to_string(),
        None => value,
    }
}

/// App icon as a `data:image/tiff;base64,...` URL (WKWebView renders TIFF natively).
fn icon_for_app(app: &NSRunningApplication, name: &str) -> Option<String> {
    if let Some(cached) = icon_cache()
        .lock()
        .unwrap_or_else(poisoned_inner)
        .get(name)
        .cloned()
    {
        return cached;
    }
    let encoded = app.icon().and_then(|icon| {
        let data = icon.TIFFRepresentation()?;
        let bytes = data.to_vec();
        Some(format!(
            "data:image/tiff;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    });
    icon_cache()
        .lock()
        .unwrap_or_else(poisoned_inner)
        .insert(name.to_string(), encoded.clone());
    encoded
}

struct ForegroundEntry {
    window: usize,
    pid: u32,
    name: String,
    captured: Instant,
}

fn foreground_unknown_persists(unidentified_for: Duration) -> bool {
    unidentified_for >= FOREGROUND_UNKNOWN_GRACE
}

#[derive(Default)]
struct ForegroundCache {
    entry: Option<ForegroundEntry>,
    unidentified_since: Option<Instant>,
}

impl ForegroundCache {
    fn note_identified(&mut self) {
        self.unidentified_since = None;
    }

    fn note_unidentified(&mut self, now: Instant) -> bool {
        let since = *self.unidentified_since.get_or_insert(now);
        foreground_unknown_persists(now.saturating_duration_since(since))
    }

    fn get(&self, window: usize, pid: u32, now: Instant) -> Option<String> {
        let entry = self.entry.as_ref()?;
        if entry.window != window || entry.pid != pid {
            return None;
        }
        if now.saturating_duration_since(entry.captured) >= FOREGROUND_CACHE_TTL {
            return None;
        }
        Some(entry.name.clone())
    }

    fn store(&mut self, window: usize, pid: u32, name: &str, now: Instant) {
        self.entry = Some(ForegroundEntry {
            window,
            pid,
            name: name.to_string(),
            captured: now,
        });
    }
}

fn foreground_cache() -> &'static Mutex<ForegroundCache> {
    static CACHE: OnceLock<Mutex<ForegroundCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ForegroundCache::default()))
}

pub fn reset_foreground_unknown_grace() {
    foreground_cache()
        .lock()
        .unwrap_or_else(poisoned_inner)
        .note_identified();
}

/// Name of the frontmost application. The cache is keyed by pid (the macOS
/// equivalent of the Windows hwnd+pid pair) so the hot loop avoids repeated lookups.
pub fn get_foreground_process_name() -> Option<String> {
    let workspace = NSWorkspace::sharedWorkspace();
    let app = workspace.frontmostApplication()?;
    let pid = app.processIdentifier();
    if pid <= 0 {
        return None;
    }
    let pid = pid as u32;
    let now = Instant::now();
    let key = pid as usize;
    {
        let cache = foreground_cache().lock().unwrap_or_else(poisoned_inner);
        if let Some(name) = cache.get(key, pid, now) {
            return Some(name);
        }
    }
    let name = executable_name(&app)?;
    let mut cache = foreground_cache().lock().unwrap_or_else(poisoned_inner);
    cache.store(key, pid, &name, now);
    Some(name)
}

pub fn list_running_processes() -> Vec<ProcessInfo> {
    let workspace = NSWorkspace::sharedWorkspace();
    let mut unique: HashMap<String, ProcessInfo> = HashMap::new();
    for app in workspace.runningApplications().to_vec() {
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        let Some(name) = executable_name(&app) else {
            continue;
        };
        let display_name = display_name(&app, &name);
        let icon_base64 = icon_for_app(&app, &name);
        unique.entry(name.clone()).or_insert(ProcessInfo {
            name,
            display_name,
            pid: app.processIdentifier().max(0) as u32,
            icon_base64,
        });
    }
    let mut result: Vec<_> = unique.into_values().collect();
    result.sort_by_cached_key(|p| p.display_name.to_lowercase());
    result
}

pub const PROCESS_LIST_BLOCKED_REASON: &str = "Blocked by process list";
pub const PROCESS_LIST_UNKNOWN_REASON: &str =
    "Blocked by process list: foreground application could not be identified";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ForegroundMatch {
    Identified { is_in_list: bool },
    Unidentified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProcessListVerdict {
    Allow,
    Blocked,
    Unidentified,
}

fn process_list_verdict(
    mode: super::ProcessListMode,
    foreground: ForegroundMatch,
) -> ProcessListVerdict {
    match (mode, foreground) {
        (super::ProcessListMode::Whitelist, ForegroundMatch::Identified { is_in_list: true }) => {
            ProcessListVerdict::Allow
        }
        (super::ProcessListMode::Whitelist, ForegroundMatch::Identified { is_in_list: false }) => {
            ProcessListVerdict::Blocked
        }
        (super::ProcessListMode::Whitelist, ForegroundMatch::Unidentified) => {
            ProcessListVerdict::Unidentified
        }
        (super::ProcessListMode::Blacklist, ForegroundMatch::Identified { is_in_list: true }) => {
            ProcessListVerdict::Blocked
        }
        (super::ProcessListMode::Blacklist, ForegroundMatch::Identified { is_in_list: false }) => {
            ProcessListVerdict::Allow
        }
        (super::ProcessListMode::Blacklist, ForegroundMatch::Unidentified) => {
            ProcessListVerdict::Allow
        }
    }
}

pub fn check_process_list(config: &ClickerConfig) -> Option<String> {
    if !config.process_list_enabled {
        return None;
    }
    let foreground = match get_foreground_process_name() {
        Some(name) => {
            foreground_cache()
                .lock()
                .unwrap_or_else(poisoned_inner)
                .note_identified();
            ForegroundMatch::Identified {
                is_in_list: config
                    .process_list_entries
                    .iter()
                    .any(|entry| entry.enabled && normalize_process_name(&entry.name) == name),
            }
        }
        None => ForegroundMatch::Unidentified,
    };
    match process_list_verdict(config.process_list_mode, foreground) {
        ProcessListVerdict::Allow => {
            foreground_cache()
                .lock()
                .unwrap_or_else(poisoned_inner)
                .note_identified();
            None
        }
        ProcessListVerdict::Blocked => Some(String::from(PROCESS_LIST_BLOCKED_REASON)),
        ProcessListVerdict::Unidentified => {
            let persists = foreground_cache()
                .lock()
                .unwrap_or_else(poisoned_inner)
                .note_unidentified(Instant::now());
            persists.then(|| String::from(PROCESS_LIST_UNKNOWN_REASON))
        }
    }
}

/// Cmd+Tab (the macOS app switcher), read through the hotkey key-state table.
pub fn is_task_switcher_active() -> bool {
    (crate::hotkeys::is_vk_down(VK_LWIN as i32) || crate::hotkeys::is_vk_down(VK_RWIN as i32))
        && crate::hotkeys::is_vk_down(VK_TAB as i32)
}

pub fn is_process_running(name: &str) -> bool {
    let target = normalize_process_name(name);
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .to_vec()
        .iter()
        .any(|app| executable_name(app).is_some_and(|exe| exe == target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_names_are_platform_normalized() {
        assert_eq!(normalize_process_name("Safari.app"), "safari");
        assert_eq!(normalize_process_name("RTSS.exe"), "rtss");
    }

    #[test]
    fn foreground_cache_reuses_entry_only_for_same_window_and_pid() {
        let base = Instant::now();
        let mut cache = ForegroundCache::default();
        assert_eq!(cache.get(100, 7, base), None);

        cache.store(100, 7, "alpha.exe", base);
        assert_eq!(cache.get(100, 7, base).as_deref(), Some("alpha.exe"));
        assert_eq!(
            cache
                .get(100, 7, base + Duration::from_millis(999))
                .as_deref(),
            Some("alpha.exe")
        );
        assert_eq!(cache.get(100, 7, base + FOREGROUND_CACHE_TTL), None);

        assert_eq!(cache.get(200, 7, base), None);
        assert_eq!(cache.get(100, 8, base), None);

        cache.store(200, 9, "beta.exe", base);
        assert_eq!(cache.get(100, 7, base), None);
        assert_eq!(cache.get(200, 9, base).as_deref(), Some("beta.exe"));
    }

    #[test]
    fn foreground_unknown_persists_only_after_grace_window() {
        assert!(!foreground_unknown_persists(Duration::ZERO));
        assert!(!foreground_unknown_persists(Duration::from_millis(10)));
        assert!(!foreground_unknown_persists(
            FOREGROUND_UNKNOWN_GRACE - Duration::from_millis(1)
        ));
        assert!(foreground_unknown_persists(FOREGROUND_UNKNOWN_GRACE));
        assert!(foreground_unknown_persists(FOREGROUND_UNKNOWN_GRACE * 4));
    }

    #[test]
    fn unidentified_foreground_streak_needs_grace_and_resets_on_identification() {
        let base = Instant::now();
        let mut cache = ForegroundCache::default();

        assert!(!cache.note_unidentified(base));
        assert!(!cache.note_unidentified(base + Duration::from_millis(100)));
        assert!(
            !cache.note_unidentified(base + FOREGROUND_UNKNOWN_GRACE - Duration::from_millis(1))
        );
        assert!(cache.note_unidentified(base + FOREGROUND_UNKNOWN_GRACE));
        assert!(cache.note_unidentified(base + Duration::from_millis(900)));

        cache.note_identified();
        assert!(!cache.note_unidentified(base + Duration::from_millis(1000)));
        assert!(!cache.note_unidentified(base + Duration::from_millis(1200)));
        assert!(
            cache.note_unidentified(base + Duration::from_millis(1000) + FOREGROUND_UNKNOWN_GRACE)
        );
    }

    #[test]
    fn resetting_the_foreground_grace_restarts_the_streak() {
        let base = Instant::now();

        {
            let mut cache = foreground_cache().lock().unwrap_or_else(poisoned_inner);
            assert!(!cache.note_unidentified(base));
            assert!(cache.note_unidentified(base + FOREGROUND_UNKNOWN_GRACE));
        }

        reset_foreground_unknown_grace();

        {
            let mut cache = foreground_cache().lock().unwrap_or_else(poisoned_inner);
            assert!(!cache.note_unidentified(base + FOREGROUND_UNKNOWN_GRACE));
            assert!(cache.note_unidentified(base + FOREGROUND_UNKNOWN_GRACE * 2));
        }

        reset_foreground_unknown_grace();
    }

    #[test]
    fn process_list_verdict_covers_both_modes_and_foreground_states() {
        use crate::engine::ProcessListMode::{Blacklist, Whitelist};

        assert_eq!(
            process_list_verdict(Whitelist, ForegroundMatch::Identified { is_in_list: true }),
            ProcessListVerdict::Allow
        );
        assert_eq!(
            process_list_verdict(Whitelist, ForegroundMatch::Identified { is_in_list: false }),
            ProcessListVerdict::Blocked
        );
        assert_eq!(
            process_list_verdict(Whitelist, ForegroundMatch::Unidentified),
            ProcessListVerdict::Unidentified
        );
        assert_eq!(
            process_list_verdict(Blacklist, ForegroundMatch::Identified { is_in_list: true }),
            ProcessListVerdict::Blocked
        );
        assert_eq!(
            process_list_verdict(Blacklist, ForegroundMatch::Identified { is_in_list: false }),
            ProcessListVerdict::Allow
        );
        assert_eq!(
            process_list_verdict(Blacklist, ForegroundMatch::Unidentified),
            ProcessListVerdict::Allow
        );
    }
}
