use git2::{Reference, Repository};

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
}
