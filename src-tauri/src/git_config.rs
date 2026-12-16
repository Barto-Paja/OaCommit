use git2::{Config, ConfigLevel, Repository};
use serde::Serialize;

#[derive(Serialize)]
pub struct GitConfigEntry {
    pub key: String,
    pub value: String,
}

fn open_config(repo_path: Option<&str>, scope: &str) -> Result<Config, String> {
    match scope {
        "global" => {
            let mut config = Config::open_default().map_err(|error| error.to_string())?;
            config.open_global().map_err(|error| error.to_string())
        }
        "local" => {
            let repo_path = repo_path
                .filter(|path| !path.trim().is_empty())
                .ok_or_else(|| "Open a repository to edit its local Git settings.".to_string())?;
            let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
            let config = repo.config().map_err(|error| error.to_string())?;
            config
                .open_level(ConfigLevel::Local)
                .map_err(|error| error.to_string())
        }
        _ => Err("Choose either global or repository Git settings.".to_string()),
    }
}

pub fn read(repo_path: Option<&str>, scope: &str) -> Result<Vec<GitConfigEntry>, String> {
    let config = open_config(repo_path, scope)?;
    let mut entries = config.entries(None).map_err(|error| error.to_string())?;
    let mut values = Vec::new();

    while let Some(entry) = entries.next() {
        let entry = entry.map_err(|error| error.to_string())?;
        if let (Some(key), Some(value)) = (entry.name(), entry.value()) {
            values.push(GitConfigEntry {
                key: key.to_string(),
                value: value.to_string(),
            });
        }
    }

    values.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(values)
}

pub fn save_identity(
    repo_path: Option<&str>,
    scope: &str,
    name: &str,
    email: &str,
) -> Result<(), String> {
    let name = name.trim();
    let email = email.trim();
    if name.is_empty() || email.is_empty() {
        return Err("Enter both a Git user name and email address.".to_string());
    }

    let mut config = open_config(repo_path, scope)?;
    config
        .set_str("user.name", name)
        .map_err(|error| error.to_string())?;
    config
        .set_str("user.email", email)
        .map_err(|error| error.to_string())
}

pub fn set_value(
    repo_path: Option<&str>,
    scope: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Enter a Git configuration key.".to_string());
    }

    open_config(repo_path, scope)?
        .set_str(key, value)
        .map_err(|error| error.to_string())
}

pub fn remove_value(repo_path: Option<&str>, scope: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Choose a Git configuration key to remove.".to_string());
    }

    open_config(repo_path, scope)?
        .remove(key)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TestRepo(PathBuf);

    impl TestRepo {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("oacommit-config-test-{unique}"));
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
    fn saves_and_removes_repository_local_git_settings() {
        let repo = TestRepo::new();
        save_identity(Some(repo.path()), "local", "A User", "a@example.com").unwrap();
        set_value(Some(repo.path()), "local", "init.defaultBranch", "main").unwrap();

        let entries = read(Some(repo.path()), "local").unwrap();
        assert!(entries
            .iter()
            .any(|entry| { entry.key == "user.name" && entry.value == "A User" }));
        assert!(entries
            .iter()
            .any(|entry| { entry.key == "user.email" && entry.value == "a@example.com" }));
        assert!(entries.iter().any(|entry| {
            entry.key.eq_ignore_ascii_case("init.defaultBranch") && entry.value == "main"
        }));
        assert_eq!(
            Repository::open(repo.path())
                .unwrap()
                .signature()
                .unwrap()
                .name(),
            Some("A User")
        );

        remove_value(Some(repo.path()), "local", "init.defaultBranch").unwrap();
        assert!(!read(Some(repo.path()), "local")
            .unwrap()
            .iter()
            .any(|entry| entry.key.eq_ignore_ascii_case("init.defaultBranch")));
    }
}
