use crate::core::branch::BranchInfo as CoreBranchInfo;
use crate::core::commit::CommitInfo as CoreCommitInfo;
use crate::core::repo_state::RepositoryState as CoreRepoState;
use crate::view_models::commit::Commit as CommitView;
use git2::{BranchType, Oid, Repository};
use std::path::Path;

pub struct GitGate {
    pub path: String,
    pub commit: Option<Oid>,
    is_repository: bool,
    pub error_message: Option<String>,
    pub url: String,

    pub state: CoreRepoState,
}

impl GitGate {
    pub fn new() -> GitGate {
        GitGate {
            path: String::new(),
            commit: None,
            is_repository: false,
            error_message: None,
            url: String::new(),
            state: CoreRepoState::new(),
        }
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        // Build a fresh snapshot first so a failed refresh cannot leave a mix of
        // data from two different repositories in the UI.
        let repository = Repository::open(&self.path).map_err(|e| e.to_string())?;
        let current_branch = match repository.head() {
            Ok(head) if head.is_branch() => head.shorthand().map(str::to_owned),
            Ok(_) => None,
            Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
            Err(error) => return Err(error.to_string()),
        };

        let commits = Self::read_commits(&repository)?;
        let branches = Self::read_branches(&repository, current_branch.as_deref())?;

        self.state.commits = commits;
        self.state.branches = branches;
        self.state.current_branch = current_branch;
        self.error_message = None;
        Ok(())
    }

    fn read_commits(repository: &Repository) -> Result<Vec<CoreCommitInfo>, String> {
        let mut revwalk = repository.revwalk().map_err(|e| e.to_string())?;
        match revwalk.push_head() {
            Ok(()) => {}
            // A newly initialized repository has no commits yet.
            Err(error) if error.code() == git2::ErrorCode::UnbornBranch => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        }
        let mut commits = Vec::new();
        for oid in revwalk {
            let oid = oid.map_err(|e| e.to_string())?;
            let commit = repository.find_commit(oid).map_err(|e| e.to_string())?;
            let summary = commit.summary().unwrap_or("No message").to_string();
            let hash = commit.id().to_string();
            let author = commit.author().name().unwrap_or("Unknown").to_string();
            let date = commit.time().seconds();
            commits.push(CoreCommitInfo {
                id: hash,
                timestamp: date,
                author,
                message: summary,
            });
        }
        Ok(commits)
    }

    fn read_branches(
        repository: &Repository,
        head_branch_name: Option<&str>,
    ) -> Result<Vec<CoreBranchInfo>, String> {
        let mut branches = Vec::new();
        for branch in repository
            .branches(Some(BranchType::Local))
            .map_err(|e| e.to_string())?
        {
            let (branch, _) = branch.map_err(|e| e.to_string())?;
            if let Some(name) = branch.name().map_err(|e| e.to_string())? {
                branches.push(CoreBranchInfo::new_local_head(
                    name.to_owned(),
                    head_branch_name == Some(name),
                ));
            }
        }
        for branch in repository
            .branches(Some(BranchType::Remote))
            .map_err(|e| e.to_string())?
        {
            let (branch, _) = branch.map_err(|e| e.to_string())?;
            if let Some(name) = branch.name().map_err(|e| e.to_string())? {
                branches.push(CoreBranchInfo::new_remote(name.to_owned()));
            }
        }
        Ok(branches)
    }

    pub fn build_commit_view_models(&self) -> Vec<CommitView> {
        let mut commit_views = Vec::new();
        for commit in &self.state.commits {
            commit_views.push(CommitView::from(commit));
        }
        commit_views
    }

    pub fn init(&mut self) -> Result<(), String> {
        Repository::init(&self.path)
            .map_err(|error| format!("Nie udało się zainicjalizować repozytorium: {error}"))?;
        self.is_repository = true;
        Ok(())
    }

    pub fn clone(&mut self) -> Result<(), String> {
        let path = Path::new(&self.path);
        git2::build::RepoBuilder::new()
            .clone(&self.url, path)
            .map_err(|error| format!("Nie udało się sklonować repozytorium: {error}"))?;
        self.is_repository = true;
        Ok(())
    }
}
