use crate::core::commit::CommitInfo as CoreCommit;
use serde::Serialize;

#[derive(Serialize)]
pub struct Commit {
    pub hash: String,
    pub message: String,
    pub author: String,
    pub date: String,
    pub branches: Vec<String>,
    pub parents: Vec<String>,
    pub is_head: bool,
    pub icon: String,
}

impl From<&CoreCommit> for Commit {
    fn from(c: &CoreCommit) -> Self {
        Self {
            hash: c.id.clone(),
            message: c.message.clone(),
            author: c.author.clone(),
            date: format!("{}", chrono::NaiveDateTime::from_timestamp(c.timestamp, 0)),
            branches: Vec::new(),
            parents: Vec::new(),
            is_head: false, // ustawisz później w mappingu z branch info
            icon: "leaf".into(),
        }
    }
}

impl Commit {
    pub fn set_branches(&mut self, branches: Vec<String>) {
        self.branches = branches;
    }

    pub fn set_parents(&mut self, parents: Vec<String>) {
        self.parents = parents;
    }
}
