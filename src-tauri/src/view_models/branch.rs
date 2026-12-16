use git2::{build::CheckoutBuilder, BranchType, Reference, Repository, RepositoryState};

pub fn create(repo_path: &str, branch_name: &str) -> Result<(), String> {
    let branch_name = branch_name.trim();
    if branch_name.is_empty() {
        return Err("Enter a name for the new branch.".to_string());
    }
    if !Reference::is_valid_name(&format!("refs/heads/{branch_name}")) {
        return Err(format!("'{branch_name}' is not a valid branch name."));
    }

    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let head = repository.head().map_err(|error| {
        if error.code() == git2::ErrorCode::UnbornBranch {
            "Create a commit before creating a branch.".to_string()
        } else {
            error.to_string()
        }
    })?;
    let commit = head.peel_to_commit().map_err(|error| error.to_string())?;
    repository
        .branch(branch_name, &commit, false)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub fn switch(repo_path: &str, branch_name: &str) -> Result<(), String> {
    let branch_name = branch_name.trim();
    if branch_name.is_empty() || !Reference::is_valid_name(&format!("refs/heads/{branch_name}")) {
        return Err(format!("'{branch_name}' is not a valid local branch name."));
    }

    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    if repository.state() != RepositoryState::Clean {
        return Err("Finish or abort the current Git operation before switching branches.".to_string());
    }
    let branch = repository
        .find_branch(branch_name, BranchType::Local)
        .map_err(|error| error.to_string())?;
    let reference_name = branch
        .get()
        .name()
        .ok_or_else(|| "The selected branch has an invalid reference name.".to_string())?
        .to_string();
    let target = branch
        .get()
        .peel_to_tree()
        .map_err(|error| error.to_string())?;

    repository
        .checkout_tree(target.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|error| {
            format!("Could not switch branches without overwriting local changes: {error}")
        })?;
    repository
        .set_head(&reference_name)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct TestRepo(PathBuf);

    impl TestRepo {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "oacommit-branch-test-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Repository::init(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }

        fn create_initial_commit(&self) {
            let repository = Repository::open(self.path()).unwrap();
            let signature = git2::Signature::now("Test User", "test@example.com").unwrap();
            let tree_id = repository.index().unwrap().write_tree().unwrap();
            let tree = repository.find_tree(tree_id).unwrap();
            repository
                .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
                .unwrap();
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_branch_at_current_commit_without_switching() {
        let test_repo = TestRepo::new();
        test_repo.create_initial_commit();
        let current_branch = Repository::open(test_repo.path())
            .unwrap()
            .head()
            .unwrap()
            .shorthand()
            .unwrap()
            .to_string();

        create(test_repo.path(), "feature/example").unwrap();

        let repository = Repository::open(test_repo.path()).unwrap();
        assert!(repository.find_branch("feature/example", git2::BranchType::Local).is_ok());
        assert_eq!(repository.head().unwrap().shorthand(), Some(current_branch.as_str()));
    }

    #[test]
    fn rejects_invalid_duplicate_and_unborn_branch_creation() {
        let test_repo = TestRepo::new();
        assert!(create(test_repo.path(), "feature").unwrap_err().contains("Create a commit"));

        test_repo.create_initial_commit();
        assert!(create(test_repo.path(), "bad name").is_err());
        create(test_repo.path(), "feature").unwrap();
        assert!(create(test_repo.path(), "feature").is_err());
    }

    #[test]
    fn switches_local_branch_and_preserves_non_conflicting_worktree_changes() {
        let test_repo = TestRepo::new();
        test_repo.create_initial_commit();
        create(test_repo.path(), "feature").unwrap();
        fs::write(test_repo.0.join("local-note.txt"), "keep this change").unwrap();

        switch(test_repo.path(), "feature").unwrap();

        let repository = Repository::open(test_repo.path()).unwrap();
        assert_eq!(repository.head().unwrap().shorthand(), Some("feature"));
        assert_eq!(
            fs::read_to_string(test_repo.0.join("local-note.txt")).unwrap(),
            "keep this change"
        );
    }
}
