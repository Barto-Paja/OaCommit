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

pub fn merge(repo_path: &str, branch_name: &str) -> Result<String, String> {
    let branch_name = branch_name.trim();
    if branch_name.is_empty() || !Reference::is_valid_name(&format!("refs/heads/{branch_name}")) {
        return Err(format!("'{branch_name}' is not a valid local branch name."));
    }

    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let target_id = repository
        .find_branch(branch_name, BranchType::Local)
        .map_err(|error| error.to_string())?
        .get()
        .target()
        .ok_or_else(|| format!("Branch '{branch_name}' has no commit."))?;
    drop(repository);
    merge_target(repo_path, target_id, branch_name)
}

pub fn merge_target(
    repo_path: &str,
    target_id: git2::Oid,
    branch_name: &str,
) -> Result<String, String> {
    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    if repository.state() != RepositoryState::Clean {
        return Err("Finish or abort the current Git operation before merging.".to_string());
    }
    if !repository
        .statuses(None)
        .map_err(|error| error.to_string())?
        .is_empty()
    {
        return Err("Commit or discard local changes before merging branches.".to_string());
    }
    let head = repository.head().map_err(|error| error.to_string())?;
    let current_reference = head
        .name()
        .ok_or_else(|| "Merge requires an attached local branch.".to_string())?
        .to_string();
    let ours = head.peel_to_commit().map_err(|error| error.to_string())?;
    let theirs = repository
        .find_commit(target_id)
        .map_err(|error| error.to_string())?;

    if ours.id() == theirs.id() {
        return Ok("already up to date".to_string());
    }

    let base_id = repository
        .merge_base(ours.id(), theirs.id())
        .map_err(|error| format!("Branches have no common ancestor: {error}"))?;
    if base_id == theirs.id() {
        return Ok("already up to date".to_string());
    }

    let base = repository.find_commit(base_id).map_err(|error| error.to_string())?;
    let base_tree = base.tree().map_err(|error| error.to_string())?;
    let ours_tree = ours.tree().map_err(|error| error.to_string())?;
    let theirs_tree = theirs.tree().map_err(|error| error.to_string())?;
    let mut merge_index = repository
        .merge_trees(&base_tree, &ours_tree, &theirs_tree, None)
        .map_err(|error| error.to_string())?;

    if merge_index.has_conflicts() {
        return Err(format!(
            "Cannot merge '{branch_name}' because it conflicts with the current branch. No merge was applied."
        ));
    }

    let tree_id = merge_index
        .write_tree_to(&repository)
        .map_err(|error| error.to_string())?;
    let tree = repository.find_tree(tree_id).map_err(|error| error.to_string())?;
    let signature = repository.signature().map_err(|error| error.to_string())?;
    let is_fast_forward = base_id == ours.id();
    let message = if is_fast_forward {
        format!("Fast-forward merge of '{branch_name}'")
    } else {
        format!("Merge branch '{branch_name}'")
    };
    let commit_id = if is_fast_forward {
        theirs.id()
    } else {
        repository
            .commit(None, &signature, &signature, &message, &tree, &[&ours, &theirs])
            .map_err(|error| error.to_string())?
    };

    repository
        .checkout_tree(tree.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|error| format!("Could not apply the merge safely: {error}"))?;
    let mut index = repository.index().map_err(|error| error.to_string())?;
    index.read_tree(&tree).map_err(|error| error.to_string())?;
    index.write().map_err(|error| error.to_string())?;
    repository
        .find_reference(&current_reference)
        .and_then(|mut reference| reference.set_target(commit_id, &message))
        .map_err(|error| error.to_string())?;

    Ok(if is_fast_forward {
        "fast-forward"
    } else {
        "merge commit"
    }
    .to_string())
}

pub fn rebase(repo_path: &str, upstream_name: &str) -> Result<String, String> {
    let upstream_name = upstream_name.trim();
    if upstream_name.is_empty()
        || !Reference::is_valid_name(&format!("refs/heads/{upstream_name}"))
    {
        return Err(format!("'{upstream_name}' is not a valid local branch name."));
    }

    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    if repository.state() != RepositoryState::Clean {
        return Err("Finish or abort the current Git operation before rebasing.".to_string());
    }
    if !repository
        .statuses(None)
        .map_err(|error| error.to_string())?
        .is_empty()
    {
        return Err("Commit or discard local changes before rebasing branches.".to_string());
    }

    let head = repository.head().map_err(|error| error.to_string())?;
    let current_reference = head
        .name()
        .ok_or_else(|| "Rebase requires an attached local branch.".to_string())?
        .to_string();
    let current = head.peel_to_commit().map_err(|error| error.to_string())?;
    let upstream = repository
        .find_branch(upstream_name, BranchType::Local)
        .map_err(|error| error.to_string())?;
    let upstream_commit = upstream
        .get()
        .peel_to_commit()
        .map_err(|error| error.to_string())?;
    if current.id() == upstream_commit.id() {
        return Ok("already up to date".to_string());
    }

    let base_id = repository
        .merge_base(current.id(), upstream_commit.id())
        .map_err(|error| format!("Branches have no common ancestor: {error}"))?;
    let mut commits_to_replay = Vec::new();
    let mut cursor = current;
    while cursor.id() != base_id {
        if cursor.parent_count() > 1 {
            return Err("Rebase of merge commits is not supported yet.".to_string());
        }
        commits_to_replay.push(cursor.id());
        cursor = cursor
            .parent(0)
            .map_err(|error| format!("Could not find the rebase base commit: {error}"))?;
    }

    let committer = repository.signature().map_err(|error| error.to_string())?;
    let mut rewritten_parent = upstream_commit;
    let replay_count = commits_to_replay.len();
    for commit_id in commits_to_replay.into_iter().rev() {
        let original = repository.find_commit(commit_id).map_err(|error| error.to_string())?;
        let original_parent = original
            .parent(0)
            .map_err(|error| error.to_string())?;
        let base_tree = original_parent.tree().map_err(|error| error.to_string())?;
        let ours_tree = rewritten_parent.tree().map_err(|error| error.to_string())?;
        let theirs_tree = original.tree().map_err(|error| error.to_string())?;
        let mut replay_index = repository
            .merge_trees(&base_tree, &ours_tree, &theirs_tree, None)
            .map_err(|error| error.to_string())?;
        if replay_index.has_conflicts() {
            return Err(format!(
                "Rebase conflicts while replaying '{}'. No changes were applied.",
                original.summary().unwrap_or("commit")
            ));
        }

        let tree_id = replay_index
            .write_tree_to(&repository)
            .map_err(|error| error.to_string())?;
        let tree = repository.find_tree(tree_id).map_err(|error| error.to_string())?;
        let author = original.author();
        let message = original.message().unwrap_or("Rebased commit");
        let rewritten_id = repository
            .commit(
                None,
                &author,
                &committer,
                message,
                &tree,
                &[&rewritten_parent],
            )
            .map_err(|error| error.to_string())?;
        rewritten_parent = repository
            .find_commit(rewritten_id)
            .map_err(|error| error.to_string())?;
    }

    let rebased_tree = rewritten_parent.tree().map_err(|error| error.to_string())?;
    repository
        .checkout_tree(rebased_tree.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|error| format!("Could not apply the rebase safely: {error}"))?;
    let mut index = repository.index().map_err(|error| error.to_string())?;
    index.read_tree(&rebased_tree).map_err(|error| error.to_string())?;
    index.write().map_err(|error| error.to_string())?;
    repository
        .find_reference(&current_reference)
        .and_then(|mut reference| {
            reference.set_target(rewritten_parent.id(), &format!("rebase onto {upstream_name}"))
        })
        .map_err(|error| error.to_string())?;

    Ok(if replay_count == 0 {
        "fast-forward"
    } else {
        "rebased commits"
    }
    .to_string())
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

    fn commit_file(repo_path: &str, file_name: &str, content: &str, message: &str) {
        let repository = Repository::open(repo_path).unwrap();
        let path = PathBuf::from(repo_path).join(file_name);
        fs::write(&path, content).unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(std::path::Path::new(file_name)).unwrap();
        let tree_id = index.write_tree().unwrap();
        index.write().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let parent = repository.head().unwrap().peel_to_commit().unwrap();
        let signature = git2::Signature::now("Test User", "test@example.com").unwrap();
        repository
            .commit(Some("HEAD"), &signature, &signature, message, &tree, &[&parent])
            .unwrap();
    }

    fn create_branch_commit(
        repo_path: &str,
        branch_name: &str,
        parent_id: git2::Oid,
        file_name: &str,
        content: &str,
    ) {
        let repository = Repository::open(repo_path).unwrap();
        let parent = repository.find_commit(parent_id).unwrap();
        let parent_tree = parent.tree().unwrap();
        let blob_id = repository.blob(content.as_bytes()).unwrap();
        let mut tree_builder = repository.treebuilder(Some(&parent_tree)).unwrap();
        tree_builder.insert(file_name, blob_id, 0o100644).unwrap();
        let tree_id = tree_builder.write().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let signature = git2::Signature::now("Test User", "test@example.com").unwrap();
        let commit_id = repository
            .commit(None, &signature, &signature, "branch change", &tree, &[&parent])
            .unwrap();
        let commit = repository.find_commit(commit_id).unwrap();
        repository.branch(branch_name, &commit, false).unwrap();
    }

    fn setup_diverged_repository(conflicting: bool) -> (TestRepo, String) {
        let test_repo = TestRepo::new();
        test_repo.create_initial_commit();
        let branch = Repository::open(test_repo.path())
            .unwrap()
            .head()
            .unwrap()
            .shorthand()
            .unwrap()
            .to_string();
        commit_file(test_repo.path(), "shared.txt", "base\n", "base");
        let base_id = Repository::open(test_repo.path())
            .unwrap()
            .head()
            .unwrap()
            .target()
            .unwrap();
        create_branch_commit(
            test_repo.path(),
            "feature",
            base_id,
            if conflicting { "shared.txt" } else { "feature.txt" },
            if conflicting { "feature change\n" } else { "feature\n" },
        );
        commit_file(
            test_repo.path(),
            "shared.txt",
            if conflicting { "main change\n" } else { "base\n" },
            "main change",
        );
        (test_repo, branch)
    }

    #[test]
    fn merges_diverged_branches_and_creates_a_two_parent_commit() {
        let (test_repo, _) = setup_diverged_repository(false);

        assert_eq!(merge(test_repo.path(), "feature").unwrap(), "merge commit");

        let repository = Repository::open(test_repo.path()).unwrap();
        let head = repository.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(head.parent_count(), 2);
        assert_eq!(fs::read_to_string(test_repo.0.join("feature.txt")).unwrap(), "feature\n");
    }

    #[test]
    fn fast_forwards_when_target_branch_is_ahead() {
        let test_repo = TestRepo::new();
        test_repo.create_initial_commit();
        let base_id = Repository::open(test_repo.path())
            .unwrap()
            .head()
            .unwrap()
            .target()
            .unwrap();
        create_branch_commit(test_repo.path(), "feature", base_id, "feature.txt", "feature\n");
        let target_head = Repository::open(test_repo.path())
            .unwrap()
            .find_branch("feature", BranchType::Local)
            .unwrap()
            .get()
            .target()
            .unwrap();

        assert_eq!(merge(test_repo.path(), "feature").unwrap(), "fast-forward");

        let repository = Repository::open(test_repo.path()).unwrap();
        assert_eq!(repository.head().unwrap().target(), Some(target_head));
        assert_eq!(repository.head().unwrap().peel_to_commit().unwrap().parent_count(), 1);
    }

    #[test]
    fn rejects_conflicts_without_changing_head_or_working_tree() {
        let (test_repo, _) = setup_diverged_repository(true);
        let repository = Repository::open(test_repo.path()).unwrap();
        let original_head = repository.head().unwrap().target().unwrap();
        drop(repository);

        assert!(merge(test_repo.path(), "feature").unwrap_err().contains("No merge was applied"));

        let repository = Repository::open(test_repo.path()).unwrap();
        assert_eq!(repository.head().unwrap().target(), Some(original_head));
        assert_eq!(fs::read_to_string(test_repo.0.join("shared.txt")).unwrap(), "main change\n");
        assert_eq!(repository.state(), RepositoryState::Clean);
    }

    #[test]
    fn rebases_current_branch_onto_upstream_and_preserves_commit_message() {
        let (test_repo, current_branch) = setup_diverged_repository(false);
        let upstream_head = Repository::open(test_repo.path())
            .unwrap()
            .find_branch("feature", BranchType::Local)
            .unwrap()
            .get()
            .target()
            .unwrap();

        assert_eq!(rebase(test_repo.path(), "feature").unwrap(), "rebased commits");

        let repository = Repository::open(test_repo.path()).unwrap();
        let head = repository.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(repository.head().unwrap().shorthand(), Some(current_branch.as_str()));
        assert_eq!(head.parent_id(0).unwrap(), upstream_head);
        assert_eq!(head.message().unwrap(), "main change");
        assert_eq!(repository.state(), RepositoryState::Clean);
    }

    #[test]
    fn rebase_conflict_does_not_change_head_or_working_tree() {
        let (test_repo, _) = setup_diverged_repository(true);
        let repository = Repository::open(test_repo.path()).unwrap();
        let original_head = repository.head().unwrap().target().unwrap();
        drop(repository);

        assert!(rebase(test_repo.path(), "feature")
            .unwrap_err()
            .contains("No changes were applied"));

        let repository = Repository::open(test_repo.path()).unwrap();
        assert_eq!(repository.head().unwrap().target(), Some(original_head));
        assert_eq!(fs::read_to_string(test_repo.0.join("shared.txt")).unwrap(), "main change\n");
        assert_eq!(repository.state(), RepositoryState::Clean);
    }
}
