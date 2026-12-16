use git2::{Cred, FetchOptions, RemoteCallbacks, Repository};
use std::path::PathBuf;

fn ssh_credentials(username: Option<&str>) -> Result<Cred, git2::Error> {
    let username = username.unwrap_or("git");
    if let Ok(credential) = Cred::ssh_key_from_agent(username) {
        return Ok(credential);
    }

    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or_else(|| git2::Error::from_str("No SSH agent or home directory is available"))?;
    for key_name in ["id_ed25519", "id_ecdsa", "id_rsa", "id_dsa"] {
        let private_key = home.join(".ssh").join(key_name);
        if !private_key.is_file() {
            continue;
        }
        let public_key = PathBuf::from(format!("{}.pub", private_key.display()));
        return Cred::ssh_key(
            username,
            public_key.is_file().then_some(public_key.as_path()),
            &private_key,
            None,
        );
    }

    Err(git2::Error::from_str(
        "No usable SSH agent or private key was found",
    ))
}

fn fetch_remote(repository: &Repository, remote_name: &str) -> Result<(), String> {
    let config = repository.config().map_err(|error| error.to_string())?;
    let mut callbacks = RemoteCallbacks::new();
    callbacks.credentials(move |url, username, allowed| {
        if allowed.is_ssh_key() {
            ssh_credentials(username)
        } else if allowed.is_user_pass_plaintext() {
            Cred::credential_helper(&config, url, username)
        } else if allowed.is_username() {
            Cred::username(username.unwrap_or("git"))
        } else {
            Cred::default()
        }
    });

    let mut options = FetchOptions::new();
    options.remote_callbacks(callbacks);
    repository
        .find_remote(remote_name)
        .and_then(|mut remote| remote.fetch(&[] as &[&str], Some(&mut options), None))
        .map_err(|error| format!("Fetch from '{remote_name}' failed: {error}"))
}

pub fn fetch_all(repo_path: &str) -> Result<Vec<String>, String> {
    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let remotes = repository
        .remotes()
        .map_err(|error| error.to_string())?
        .iter()
        .flatten()
        .map(str::to_owned)
        .collect::<Vec<_>>();

    if remotes.is_empty() {
        return Err("This repository has no remotes configured.".to_string());
    }

    for remote_name in &remotes {
        fetch_remote(&repository, remote_name)?;
    }
    Ok(remotes)
}

pub fn pull(repo_path: &str) -> Result<(Vec<String>, String), String> {
    let remotes = fetch_all(repo_path)?;
    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let head = repository.head().map_err(|error| error.to_string())?;
    let current_name = head
        .shorthand()
        .ok_or_else(|| "Pull requires an attached local branch.".to_string())?
        .to_string();
    let current = repository
        .find_branch(&current_name, git2::BranchType::Local)
        .map_err(|error| error.to_string())?;
    let upstream = current
        .upstream()
        .map_err(|_| format!("Branch '{current_name}' has no upstream configured."))?;
    let upstream_name = upstream
        .get()
        .name()
        .ok_or_else(|| "The configured upstream has an invalid reference name.".to_string())?
        .to_string();
    let upstream_id = upstream
        .get()
        .target()
        .ok_or_else(|| format!("Upstream '{upstream_name}' has no commit."))?;
    drop(upstream);
    drop(current);
    drop(head);
    drop(repository);

    let merge_result = crate::view_models::branch::merge_target(
        repo_path,
        upstream_id,
        &upstream_name,
    )?;
    Ok((remotes, merge_result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct TestRepo(PathBuf);

    impl TestRepo {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "oacommit-fetch-test-{}-{}",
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
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn create_commit(repo_path: &str, file_name: &str, content: &str, message: &str) {
        let repository = Repository::open(repo_path).unwrap();
        fs::write(PathBuf::from(repo_path).join(file_name), content).unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(std::path::Path::new(file_name)).unwrap();
        let tree_id = index.write_tree().unwrap();
        index.write().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let signature = git2::Signature::now("Test User", "test@example.com").unwrap();
        let parents = repository
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok());
        if let Some(parent) = parents {
            repository
                .commit(Some("HEAD"), &signature, &signature, message, &tree, &[&parent])
                .unwrap();
        } else {
            repository
                .commit(Some("HEAD"), &signature, &signature, message, &tree, &[])
                .unwrap();
        }
    }

    #[test]
    fn fetch_updates_remote_tracking_branches_from_local_remote() {
        let source = TestRepo::new();
        let repository = Repository::open(source.path()).unwrap();
        let signature = git2::Signature::now("Test User", "test@example.com").unwrap();
        let tree_id = repository.index().unwrap().write_tree().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let commit_id = repository
            .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();
        let commit = repository.find_commit(commit_id).unwrap();
        repository.branch("feature/fetched", &commit, false).unwrap();

        let clone_path = source.0.with_extension("clone");
        Repository::clone(source.path(), &clone_path).unwrap();

        assert_eq!(fetch_all(clone_path.to_str().unwrap()).unwrap(), ["origin"]);
        let clone = Repository::open(&clone_path).unwrap();
        assert!(clone
            .find_reference("refs/remotes/origin/feature/fetched")
            .is_ok());
        fs::remove_dir_all(clone_path).unwrap();
    }

    #[test]
    fn reports_missing_remotes_and_invalid_repository_errors() {
        let repository = TestRepo::new();
        assert!(fetch_all(repository.path())
            .unwrap_err()
            .contains("no remotes configured"));
        assert!(fetch_all("/not/a/repository").is_err());
    }

    #[test]
    fn pull_fetches_and_fast_forwards_the_current_branch() {
        let source = TestRepo::new();
        create_commit(source.path(), "base.txt", "base\n", "initial");
        let clone_path = source.0.with_extension("pull-clone");
        Repository::clone(source.path(), &clone_path).unwrap();
        create_commit(source.path(), "upstream.txt", "upstream\n", "upstream change");

        let (remotes, result) = pull(clone_path.to_str().unwrap()).unwrap();

        assert_eq!(remotes, ["origin"]);
        assert_eq!(result, "fast-forward");
        assert_eq!(
            fs::read_to_string(clone_path.join("upstream.txt")).unwrap(),
            "upstream\n"
        );
        fs::remove_dir_all(clone_path).unwrap();
    }

    #[test]
    fn pull_conflict_keeps_local_head_and_file_unchanged() {
        let source = TestRepo::new();
        create_commit(source.path(), "shared.txt", "base\n", "initial");
        let clone_path = source.0.with_extension("conflict-clone");
        Repository::clone(source.path(), &clone_path).unwrap();
        let branch_name = Repository::open(&clone_path)
            .unwrap()
            .head()
            .unwrap()
            .shorthand()
            .unwrap()
            .to_string();
        create_commit(source.path(), "shared.txt", "upstream\n", "upstream change");
        create_commit(
            clone_path.to_str().unwrap(),
            "shared.txt",
            "local\n",
            "local change",
        );
        let original_head = Repository::open(&clone_path)
            .unwrap()
            .head()
            .unwrap()
            .target()
            .unwrap();

        assert!(pull(clone_path.to_str().unwrap())
            .unwrap_err()
            .contains("No merge was applied"));

        let repository = Repository::open(&clone_path).unwrap();
        assert_eq!(repository.head().unwrap().target(), Some(original_head));
        assert_eq!(fs::read_to_string(clone_path.join("shared.txt")).unwrap(), "local\n");
        assert!(repository
            .find_reference(&format!("refs/remotes/origin/{branch_name}"))
            .is_ok());
        fs::remove_dir_all(clone_path).unwrap();
    }
}
