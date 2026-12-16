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
        let (current_branch, is_unborn) = current_branch_name(&repository)?;

        let commits = if is_unborn {
            Vec::new()
        } else {
            Self::read_commits(&repository)?
        };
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

pub(crate) fn current_branch_name(repository: &Repository) -> Result<(Option<String>, bool), String> {
    match repository.head() {
        Ok(head) if head.is_branch() => Ok((head.shorthand().map(str::to_owned), false)),
        Ok(_) => Ok((None, false)),
        Err(error) if is_unborn_head(repository, &error) => Ok((None, true)),
        Err(error) => Err(error.to_string()),
    }
}

pub(crate) fn is_unborn_head(repository: &Repository, error: &git2::Error) -> bool {
    if error.code() == git2::ErrorCode::UnbornBranch {
        return true;
    }
    if error.code() != git2::ErrorCode::NotFound {
        return false;
    }

    let Ok(head) = repository.find_reference("HEAD") else {
        return false;
    };
    let Some(target) = head.symbolic_target() else {
        return false;
    };
    if !target.starts_with("refs/heads/") {
        return false;
    }

    match repository.find_reference(target) {
        Ok(branch) => branch.target().is_none() && branch.symbolic_target().is_none(),
        Err(branch_error) => branch_error.code() == git2::ErrorCode::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Signature;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn refresh_accepts_a_new_empty_repository() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("oacommit-empty-repo-{unique}"));
        fs::create_dir_all(&path).unwrap();
        Repository::init(&path).unwrap();

        let mut gate = GitGate::new();
        gate.path = path.to_str().unwrap().to_owned();
        let refresh_result = gate.refresh();
        let changes_result = crate::view_models::changes::load(path.to_str().unwrap());
        let local_branches_result = crate::get_local_branches(path.to_str().unwrap().to_owned());
        let remote_branches_result = crate::get_remote_branches(path.to_str().unwrap().to_owned());
        let _ = fs::remove_dir_all(path);

        assert!(refresh_result.is_ok(), "{refresh_result:?}");
        assert!(gate.state.commits.is_empty());
        assert!(gate.state.current_branch.is_none());
        let changes = changes_result.unwrap();
        assert!(changes.staged.is_empty());
        assert!(changes.unstaged.is_empty());
        assert!(local_branches_result.is_ok());
        assert!(remote_branches_result.is_ok());
    }

    #[test]
    fn refresh_keeps_history_for_a_detached_head() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("oacommit-detached-repo-{unique}"));
        fs::create_dir_all(&path).unwrap();
        let repo = Repository::init(&path).unwrap();
        fs::write(path.join("file.txt"), "content\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("file.txt")).unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let signature = Signature::now("Test", "test@example.com").unwrap();
        let commit_id = repo
            .commit(Some("HEAD"), &signature, &signature, "first", &tree, &[])
            .unwrap();
        repo.set_head_detached(commit_id).unwrap();

        let mut gate = GitGate::new();
        gate.path = path.to_str().unwrap().to_owned();
        let refresh_result = gate.refresh();
        let _ = fs::remove_dir_all(path);

        assert!(refresh_result.is_ok(), "{refresh_result:?}");
        assert_eq!(gate.state.commits.len(), 1);
        assert!(gate.state.current_branch.is_none());
    }
}
