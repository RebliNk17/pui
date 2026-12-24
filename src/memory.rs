//! Persistent Auto-Memory & `/memory` Manager — stores durable user preferences,
//! repository gotchas, build/test conventions, and architecture decisions across
//! sessions, supports automatic capture + bounded context injection, and exports to AGENTS.md.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_MEMORIES: usize = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    #[default]
    Preference,
    RepoGotcha,
    BuildTest,
    Architecture,
    Decision,
}

impl MemoryKind {
    pub const ALL: [Self; 5] = [
        Self::Preference,
        Self::RepoGotcha,
        Self::BuildTest,
        Self::Architecture,
        Self::Decision,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Preference => "Preference",
            Self::RepoGotcha => "Repo gotcha",
            Self::BuildTest => "Build & test",
            Self::Architecture => "Architecture",
            Self::Decision => "Decision",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    #[default]
    Global,
    Repo(PathBuf),
}

impl MemoryScope {
    pub fn label(&self) -> String {
        match self {
            Self::Global => "Global".into(),
            Self::Repo(p) => p
                .file_name()
                .and_then(|s| s.to_str())
                .map(|n| format!("Repo · {n}"))
                .unwrap_or_else(|| "Repo".into()),
        }
    }

    pub fn applies_to(&self, cwd: &Path) -> bool {
        match self {
            Self::Global => true,
            Self::Repo(root) => cwd.starts_with(root),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub content: String,
    pub kind: MemoryKind,
    pub scope: MemoryScope,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub auto_captured: bool,
    #[serde(default)]
    pub source_session: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryStore {
    #[serde(default = "default_true")]
    pub auto_capture_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_inject_enabled: bool,
    #[serde(default)]
    pub entries: Vec<MemoryEntry>,
}

fn default_true() -> bool {
    true
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self {
            auto_capture_enabled: true,
            auto_inject_enabled: true,
            entries: Vec::new(),
        }
    }
}

pub fn default_store_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("pui").join("memory-v1").join("memories.json"))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl MemoryStore {
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create memory dir {}: {e}", parent.display()))?;
        }
        let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| format!("Cannot encode memories: {e}"))?;
        fs::write(&tmp, bytes).map_err(|e| format!("Cannot write memory temp file: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("Cannot finalize memory file: {e}"))
    }

    /// Adds a memory if an identical normalized entry doesn't already exist.
    pub fn add_memory(
        &mut self,
        content: &str,
        kind: MemoryKind,
        scope: MemoryScope,
        auto_captured: bool,
        source_session: Option<String>,
    ) -> Option<String> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return None;
        }
        let norm = trimmed.to_ascii_lowercase();
        if self
            .entries
            .iter()
            .any(|e| e.scope == scope && e.content.trim().to_ascii_lowercase() == norm)
        {
            return None;
        }
        let now = now_secs();
        let id = format!("mem-{}", &uuid::Uuid::new_v4().to_string()[..8]);
        self.entries.insert(
            0,
            MemoryEntry {
                id: id.clone(),
                content: trimmed.chars().take(500).collect(),
                kind,
                scope,
                pinned: false,
                auto_captured,
                source_session,
                created_at: now,
                updated_at: now,
            },
        );
        if self.entries.len() > MAX_MEMORIES {
            // Evict oldest unpinned entries first.
            if let Some(pos) = self.entries.iter().rposition(|e| !e.pinned) {
                self.entries.remove(pos);
            } else {
                self.entries.truncate(MAX_MEMORIES);
            }
        }
        Some(id)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() < before
    }

    pub fn toggle_pin(&mut self, id: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.pinned = !e.pinned;
            e.updated_at = now_secs();
        }
    }

    /// Deterministically captures explicit user memory cues ("remember that ...",
    /// "always use ...", "never use ...", "from now on ...") without extra LLM calls.
    pub fn maybe_auto_capture(
        &mut self,
        user_prompt: &str,
        cwd: &Path,
        session_file: Option<&str>,
    ) -> Option<String> {
        if !self.auto_capture_enabled {
            return None;
        }
        let cleaned = user_prompt.trim();
        if cleaned.len() < 12 || cleaned.len() > 420 || cleaned.starts_with('/') {
            return None;
        }
        let lower = cleaned.to_ascii_lowercase();
        let is_explicit = lower.starts_with("remember that ")
            || lower.starts_with("remember: ")
            || lower.starts_with("please remember ")
            || lower.starts_with("from now on,")
            || lower.starts_with("from now on ")
            || lower.contains("always remember to ")
            || lower.starts_with("always use ")
            || lower.starts_with("never commit ")
            || lower.starts_with("never use ");
        if !is_explicit {
            return None;
        }
        let kind = if lower.contains("test")
            || lower.contains("build")
            || lower.contains("cargo")
            || lower.contains("npm")
        {
            MemoryKind::BuildTest
        } else if lower.contains("repo") || lower.contains("branch") || lower.contains("file") {
            MemoryKind::RepoGotcha
        } else {
            MemoryKind::Preference
        };
        let scope = if kind == MemoryKind::Preference {
            MemoryScope::Global
        } else {
            MemoryScope::Repo(cwd.to_path_buf())
        };
        self.add_memory(cleaned, kind, scope, true, session_file.map(str::to_owned))
    }

    /// Compiles relevant pinned + recent Global and Repo memories into a compact,
    /// bounded block suitable for automatic context injection or AGENTS.md export.
    pub fn compile_for_cwd(&self, cwd: &Path, max_chars: usize) -> String {
        if !self.auto_inject_enabled {
            return String::new();
        }
        let mut relevant: Vec<&MemoryEntry> = self
            .entries
            .iter()
            .filter(|e| e.scope.applies_to(cwd))
            .collect();
        if relevant.is_empty() {
            return String::new();
        }
        relevant.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        let mut out = String::from("# Pui Learned Memories\n");
        for entry in relevant.into_iter().take(24) {
            let pin = if entry.pinned { " [pinned]" } else { "" };
            let line = format!(
                "- [{} · {}]{pin} {}\n",
                entry.kind.label(),
                entry.scope.label(),
                entry.content
            );
            if out.len() + line.len() > max_chars {
                break;
            }
            out.push_str(&line);
        }
        out
    }

    /// Appends repo-applicable memories to `<cwd>/AGENTS.md` (opt-in export).
    pub fn export_to_agents_md(&self, cwd: &Path) -> Result<PathBuf, String> {
        let block = self.compile_for_cwd(cwd, 6000);
        if block.trim().is_empty() {
            return Err("No memories available for this repository to export.".into());
        }
        let path = cwd.join("AGENTS.md");
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let updated = if existing.trim().is_empty() {
            block
        } else {
            format!("{}\n\n{block}", existing.trim_end())
        };
        fs::write(&path, updated).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_memory_captures_deduplicates_prioritizes_pins_and_exports() {
        let tmp = std::env::temp_dir().join(format!("pui-mem-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let mut store = MemoryStore::default();
        let id = store
            .maybe_auto_capture(
                "Remember that we run scripts/test-rust.sh for full validation",
                &tmp,
                Some("/tmp/s1.jsonl"),
            )
            .expect("explicit remember cue should auto-capture");
        // Duplicate prompt must not create a second memory.
        assert!(
            store
                .maybe_auto_capture(
                    "Remember that we run scripts/test-rust.sh for full validation",
                    &tmp,
                    None
                )
                .is_none()
        );
        store.toggle_pin(&id);
        let compiled = store.compile_for_cwd(&tmp, 2000);
        assert!(compiled.contains("[pinned]"));
        assert!(compiled.contains("scripts/test-rust.sh"));

        let agents_md = store.export_to_agents_md(&tmp).unwrap();
        assert!(
            fs::read_to_string(agents_md)
                .unwrap()
                .contains("Pui Learned Memories")
        );

        let save_path = tmp.join("memories.json");
        store.save_to(&save_path).unwrap();
        let reloaded = MemoryStore::load_from(&save_path);
        assert_eq!(reloaded.entries.len(), 1);
        assert!(reloaded.entries[0].pinned);
        let _ = fs::remove_dir_all(&tmp);
    }
}
