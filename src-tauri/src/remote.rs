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
}
