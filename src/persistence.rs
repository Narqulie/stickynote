// stickynote — persistence layer: JSON save/load to ~/.stickynote/board.json

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::note::{BORDER_STYLES, NOTE_COLORS, Note};

// ── JSON types ────────────────────────────────────────────────────────────────

/// Top-level serialisable board state.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SaveData {
    pub notes: Vec<SavedNote>,
    #[serde(default)]
    pub theme_idx: usize,
}

/// On-disk representation of a single note (transient editing state excluded).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SavedNote {
    pub content: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub font_style: String,
    #[serde(default)]
    pub border_style: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

// ── Path ──────────────────────────────────────────────────────────────────────

/// Default board file path: `~/.stickynote/board.json`.
pub fn board_path() -> PathBuf {
    let home = dirs::home_dir().expect("could not determine home directory");
    home.join(".stickynote").join("board.json")
}

// ── Load ──────────────────────────────────────────────────────────────────────

/// Load the board at `path`. A missing file is an empty board. A file that does not
/// parse is copied aside before the next save can overwrite it, and the second value
/// says where. A file that cannot be read or copied is an error.
pub fn load_board_from(path: &Path) -> io::Result<(SaveData, Option<String>)> {
    let empty = SaveData {
        notes: Vec::new(),
        theme_idx: 0,
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((empty, None)),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(data) => Ok((data, None)),
        Err(e) => {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let mut backup = path.as_os_str().to_owned();
            backup.push(format!(".corrupt-{secs}"));
            fs::copy(path, &backup)?;
            // Name first: the status bar cuts off the end.
            let name = Path::new(&backup).file_name().unwrap_or_default();
            let warning = format!("unreadable board, copy: {} ({e})", name.display());
            Ok((empty, Some(warning)))
        }
    }
}

// ── Save ──────────────────────────────────────────────────────────────────────

/// Save board state to disk, using a custom path or the default.
/// Returns an error string if writing fails.
pub fn save_board(data: &SaveData, custom_path: Option<&PathBuf>) -> Result<(), String> {
    let default = board_path();
    let path: &Path = custom_path
        .map(|p| p.as_path())
        .unwrap_or_else(|| default.as_path());
    save_board_at(data, path)
}

fn save_board_at(data: &SaveData, path: &Path) -> Result<(), String> {
    // Write beside the target and rename, so a failed write leaves the old board intact.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(parent) = target.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut tmp = target.clone().into_os_string();
    tmp.push(".tmp");
    let json = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
    let write = || -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        if let Ok(meta) = fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(&json)?;
        file.sync_all()?;
        fs::rename(&tmp, &target)
    };
    write().map_err(|e| e.to_string())
}

// ── Conversion ────────────────────────────────────────────────────────────────

impl SaveData {
    /// Convert saved notes into full `Note` instances, applying defaults for
    /// missing or invalid fields.
    pub fn into_notes(self) -> Vec<Note> {
        self.notes
            .into_iter()
            .map(|sn| {
                let color = if !sn.color.is_empty() && NOTE_COLORS.contains(&sn.color.as_str()) {
                    sn.color
                } else {
                    NOTE_COLORS[0].to_string()
                };
                let font_style = match sn.font_style.as_str() {
                    "normal" | "bold" | "italic" => sn.font_style,
                    _ => "normal".to_string(),
                };
                let border_style = if BORDER_STYLES.contains(&sn.border_style.as_str()) {
                    sn.border_style
                } else {
                    "rounded".to_string()
                };
                Note {
                    content: sn.content,
                    tags: sn.tags,
                    title: sn.title,
                    title_cursor: 0,
                    color,
                    font_style,
                    border_style,
                    editing: false,
                    cursor: 0,
                    tag_input: String::new(),
                    tag_cursor: None,
                    sel_start: None,
                    sel_end: None,
                    title_sel_start: None,
                    title_sel_end: None,
                }
            })
            .collect()
    }

    /// Build `SaveData` from a slice of `Note` references.
    pub fn from_notes(notes: &[Note], theme_idx: usize) -> Self {
        SaveData {
            notes: notes
                .iter()
                .map(|n| SavedNote {
                    content: n.content.clone(),
                    title: n.title.clone(),
                    color: n.color.clone(),
                    font_style: n.font_style.clone(),
                    border_style: n.border_style.clone(),
                    tags: n.tags.clone(),
                })
                .collect(),
            theme_idx,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_save_data_round_trip() {
        let notes = vec![
            Note {
                content: "hello world".into(),
                color: NOTE_COLORS[0].to_string(),
                font_style: "bold".into(),
                border_style: "double".into(),
                tags: vec!["urgent".into(), "todo".into()],
                ..Note::new()
            },
            Note {
                content: "second note\nmulti-line".into(),
                color: NOTE_COLORS[3].to_string(),
                font_style: "italic".into(),
                border_style: "hidden".into(),
                tags: vec!["done".into()],
                ..Note::new()
            },
        ];

        let save = SaveData::from_notes(&notes, 1);
        let json = serde_json::to_string(&save).expect("serialize");
        let restored: SaveData = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(restored.theme_idx, 1);
        assert_eq!(restored.notes.len(), 2);
        assert_eq!(restored.notes[0].content, "hello world");
        assert_eq!(restored.notes[0].font_style, "bold");
        assert_eq!(restored.notes[1].content, "second note\nmulti-line");
        assert_eq!(restored.notes[1].color, NOTE_COLORS[3]);
    }

    #[test]
    fn test_into_notes_applies_defaults() {
        let save = SaveData {
            notes: vec![SavedNote {
                content: "ok".into(),
                title: String::new(),
                color: "".into(),
                font_style: "weird".into(),
                border_style: "".into(),
                tags: vec![],
            }],
            theme_idx: 0,
        };

        let notes = save.into_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].color, NOTE_COLORS[0]);
        assert_eq!(notes[0].font_style, "normal");
        assert_eq!(notes[0].border_style, "rounded");
        assert!(!notes[0].editing);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stickynote-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("board.json")
    }

    #[test]
    fn test_unparseable_board_is_kept() {
        let path = scratch("corrupt");
        fs::write(&path, "{\"notes\": [ precious").unwrap();
        let (data, warning) = load_board_from(&path).unwrap();
        assert!(data.notes.is_empty());
        assert!(warning.is_some());
        save_board_at(&data, &path).unwrap();
        let kept = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().contains(".corrupt-"))
            .unwrap();
        assert!(fs::read_to_string(kept).unwrap().contains("precious"));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_hand_written_board_with_missing_fields_loads() {
        let path = scratch("minimal");
        fs::write(&path, r#"{"notes": [{"content": "hi"}]}"#).unwrap();
        let (data, warning) = load_board_from(&path).unwrap();
        assert!(warning.is_none());
        assert_eq!(data.into_notes()[0].content, "hi");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_board_path_is_sensible() {
        let path = board_path();
        assert!(path.to_string_lossy().contains(".stickynote/board.json"));
    }
}
