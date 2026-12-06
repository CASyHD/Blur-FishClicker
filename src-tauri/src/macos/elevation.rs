//! macOS stand-in for the Windows `elevation.rs`.
//!
//! macOS has no UAC-style "run as administrator" split that blocks synthetic input
//! to other apps (that is a Windows UIPI rule), so there is never an elevation
//! prompt. The data types and the pure label helpers are copied from the Windows
//! file because `app_state.rs` and the notifications share them.

pub const MAX_SUPPRESSED_WINDOWS: usize = 16;
pub const MAX_LABEL_CHARS: usize = 120;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevationState {
    pub elevated: bool,
    pub can_elevate: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedWindow {
    #[serde(skip_serializing)]
    pub handle: isize,
    #[serde(skip_serializing)]
    pub pid: u32,
    pub name: String,
    pub title: String,
}

pub fn process_is_elevated(_pid: u32) -> bool {
    false
}

pub fn current_process_elevated() -> bool {
    false
}

pub fn can_elevate() -> bool {
    false
}

pub fn state() -> ElevationState {
    ElevationState {
        elevated: false,
        can_elevate: false,
    }
}

pub fn clean_label(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .map(|character| {
            if character.is_control() || is_bidi_control(character) {
                ' '
            } else {
                character
            }
        })
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    let stripped = collapsed
        .strip_prefix("Administrator: ")
        .or_else(|| collapsed.strip_prefix("Administrator - "))
        .unwrap_or(collapsed.as_str());
    if stripped.chars().count() <= MAX_LABEL_CHARS {
        return stripped.to_string();
    }
    let mut truncated: String = stripped.chars().take(MAX_LABEL_CHARS).collect();
    let keep = truncated.trim_end().len();
    truncated.truncate(keep);
    truncated.push('…');
    truncated
}

fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

pub fn window_label(description: Option<String>, stem: Option<String>, title: &str) -> String {
    let picked = description
        .map(|value| clean_label(&value))
        .filter(|value| !value.is_empty())
        .or_else(|| {
            stem.map(|value| clean_label(&value))
                .filter(|value| !value.is_empty())
        });
    picked.unwrap_or_else(|| title.to_string())
}

pub fn describe_window(handle: isize, pid: u32) -> BlockedWindow {
    BlockedWindow {
        handle,
        pid,
        name: String::new(),
        title: String::new(),
    }
}

pub fn remember_suppressed(list: &mut Vec<(isize, u32)>, entry: (isize, u32)) {
    if list.contains(&entry) {
        return;
    }
    if list.len() >= MAX_SUPPRESSED_WINDOWS {
        list.remove(0);
    }
    list.push(entry);
}

/// Never prompts on macOS (see the module docs).
pub fn foreground_needs_prompt(_suppressed: &[(isize, u32)]) -> Option<(isize, u32)> {
    None
}

pub fn relaunch_elevated(_keep_autostart: bool) -> bool {
    false
}

pub fn relaunch_unelevated(_keep_autostart: bool) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_window_serializes_only_its_labels() {
        let window = BlockedWindow {
            handle: 42,
            pid: 7,
            name: String::from("Task Manager"),
            title: String::from("Task Manager"),
        };
        let value: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&window).expect("serializes"))
                .expect("valid json");
        assert_eq!(
            value,
            serde_json::json!({ "name": "Task Manager", "title": "Task Manager" })
        );
    }

    #[test]
    fn suppressed_list_dedupes_and_caps() {
        let mut list: Vec<(isize, u32)> = Vec::new();
        remember_suppressed(&mut list, (1, 10));
        remember_suppressed(&mut list, (1, 10));
        assert_eq!(list, vec![(1, 10)]);

        for index in 0..MAX_SUPPRESSED_WINDOWS + 5 {
            remember_suppressed(&mut list, (index as isize + 2, 20));
        }
        assert_eq!(list.len(), MAX_SUPPRESSED_WINDOWS);
        assert_eq!(list.first(), Some(&(7, 20)));
        assert_eq!(
            list.last(),
            Some(&((MAX_SUPPRESSED_WINDOWS + 6) as isize, 20))
        );
    }

    #[test]
    fn window_label_prefers_the_file_description() {
        assert_eq!(
            window_label(
                Some(String::from("Task Manager")),
                Some(String::from("Taskmgr")),
                "Task Manager"
            ),
            "Task Manager"
        );
        assert_eq!(
            window_label(
                Some(String::from("   ")),
                Some(String::from("Taskmgr")),
                "Task Manager"
            ),
            "Taskmgr"
        );
        assert_eq!(
            window_label(None, Some(String::from("Taskmgr")), "Task Manager"),
            "Taskmgr"
        );
        assert_eq!(
            window_label(None, None, "Administrator: Task Manager"),
            "Administrator: Task Manager"
        );
        assert_eq!(window_label(None, None, ""), "");
    }

    #[test]
    fn window_label_cleans_the_description_it_picks() {
        assert_eq!(
            window_label(Some(String::from("Acme  Tool\n")), None, "x"),
            "Acme Tool"
        );
    }

    #[test]
    fn clean_label_drops_admin_prefix_and_extra_space() {
        assert_eq!(
            clean_label("Administrator:  Command   Prompt "),
            "Command Prompt"
        );
        assert_eq!(
            clean_label("Administrator - Registry Editor"),
            "Registry Editor"
        );
        assert_eq!(clean_label("Task Manager"), "Task Manager");
        assert_eq!(clean_label("   "), "");
    }

    #[test]
    fn clean_label_caps_long_titles_without_splitting_chars() {
        let exact: String = "a".repeat(MAX_LABEL_CHARS);
        assert_eq!(clean_label(&exact), exact);

        let long: String = "é".repeat(MAX_LABEL_CHARS + 10);
        let label = clean_label(&long);
        assert_eq!(label.chars().count(), MAX_LABEL_CHARS + 1);
        assert!(label.ends_with('…'));

        let mixed: String = format!("{}{}", "a".repeat(MAX_LABEL_CHARS - 1), "é".repeat(4));
        let label = clean_label(&mixed);
        assert_eq!(
            label.chars().count(),
            MAX_LABEL_CHARS + 1,
            "a two byte char straddling the cap must not split or vanish"
        );
        assert!(label.contains('é'));
        assert!(label.ends_with('…'));
    }

    #[test]
    fn clean_label_strips_control_and_bidi_characters() {
        assert_eq!(
            clean_label("Task\u{0}Manager\u{202e}\u{2066} Pro"),
            "Task Manager Pro"
        );
        assert_eq!(clean_label("\u{202e}Admin"), "Admin");
        assert_eq!(clean_label("Line\r\nBreak"), "Line Break");
    }

    #[test]
    fn macos_is_never_elevated() {
        assert!(!current_process_elevated());
        assert!(!can_elevate());
        assert_eq!(foreground_needs_prompt(&[]), None);
    }
}
