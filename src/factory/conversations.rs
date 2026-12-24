//! Inert, bounded Factory chat records. No session paths, transport tokens or launch authority.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address {
    pub task: String,
    pub run: String,
    pub stage: usize,
    pub attempt: u8,
    /// Exact managed agent IDs, root through descendant. Names are presentation only.
    pub path: Vec<String>,
}
impl Address {
    pub fn target(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }
    pub fn label(&self) -> String {
        format!(
            "{} · {} · step {} · attempt {} · {}",
            self.task,
            self.run,
            self.stage + 1,
            self.attempt,
            self.target()
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub role: String,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub address: Address,
    pub name: String,
    pub assignment: String,
    pub entries: Vec<Entry>,
    pub status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    pub id: String,
    pub address: Option<Address>,
    pub workspace: bool,
    pub question: String,
    pub answer: String,
    pub source: String,
    pub tasks: Vec<String>,
    pub proposal: Option<String>,
    pub created_task: Option<String>,
    /// Only completed, owner-correlated adapter replies may supply Q&A history.
    #[serde(default)]
    pub answered: bool,
    #[serde(default)]
    pub repo: Option<std::path::PathBuf>,
}
impl Turn {
    pub fn new(question: &str, workspace: bool, address: Option<Address>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            address,
            workspace,
            question: question.into(),
            answer: String::new(),
            source: "Local Factory records".into(),
            tasks: Vec::new(),
            proposal: None,
            created_task: None,
            answered: false,
            repo: None,
        }
    }
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Conversations {
    pub workers: Vec<Record>,
    pub turns: Vec<Turn>,
}
impl Conversations {
    pub fn record(&self, key: &Address) -> Option<&Record> {
        self.workers.iter().find(|w| &w.address == key)
    }
    pub fn retain_worker(&mut self, record: Record) -> bool {
        if let Some(old) = self
            .workers
            .iter_mut()
            .find(|w| w.address == record.address)
        {
            if *old == record {
                return false;
            }
            *old = record;
        } else {
            if self.workers.len() >= 256 {
                self.workers.remove(0);
            }
            self.workers.push(record);
        }
        true
    }
    pub fn push(&mut self, turn: Turn) {
        if self.turns.len() >= 256 {
            self.turns.remove(0);
        }
        self.turns.push(turn);
    }
}
