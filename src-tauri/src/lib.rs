mod git;
mod git_config;
mod remote;
use git2::{BranchType, Repository};

mod core;

mod view_models;
use crate::view_models::changes::{self, ChangeSnapshot};
use crate::view_models::commit::Commit as CommitView;

use std::sync::Arc;
use tauri::State;
use tokio::sync::Mutex;

#[tauri::command]
fn get_remote_branches(repo_path: String) -> Result<Vec<(String, String)>, String> {
    let repo = Repository::open(&repo_path).map_err(|e| e.to_string())?;
    let mut mapped_branches: Vec<(String, String)> = Vec::new();

    for branch in repo
        .branches(Some(BranchType::Remote))
        .map_err(|e| e.to_string())?
    {
        let (branch, _) = branch.map_err(|e| e.to_string())?;
        if let (Some(branch_name), Some(target)) = (
            branch.name().map_err(|e| e.to_string())?,
            branch.get().target(),
        ) {
            mapped_branches.push((target.to_string(), branch_name.to_owned()));
        }
    }

    Ok(mapped_branches)
}

#[tauri::command]
fn get_local_branches(repo_path: String) -> Result<Vec<(String, String)>, String> {
    let repo = Repository::open(&repo_path).map_err(|e| e.to_string())?;
    let mut mapped_branches: Vec<(String, String)> = Vec::new();

    for branch in repo
        .branches(Some(BranchType::Local))
        .map_err(|e| e.to_string())?
    {
        let (branch, _) = branch.map_err(|e| e.to_string())?;
        if let (Some(branch_name), Some(target)) = (
            branch.name().map_err(|e| e.to_string())?,
            branch.get().target(),
        ) {
            mapped_branches.push((target.to_string(), branch_name.to_owned()));
        }
    }

    Ok(mapped_branches)
}

#[tauri::command]
fn get_current_branch(repo_path: String) -> Result<Option<String>, String> {
    let repository = Repository::open(repo_path).map_err(|error| error.to_string())?;
    git::current_branch_name(&repository).map(|(branch_name, _)| branch_name)
}

#[tauri::command]
async fn get_git_log(
    state: State<'_, Arc<Mutex<git::GitGate>>>,
    repo_path: String,
) -> Result<Vec<CommitView>, String> {
    let mut git_gate = state.lock().await;
    git_gate.path = repo_path;
    git_gate.refresh()?;
    Ok(git_gate.build_commit_view_models())
}

#[tauri::command]
async fn get_working_tree_changes(repo_path: String) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || changes::load(&repo_path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_git_config(
    repo_path: Option<String>,
    scope: String,
) -> Result<Vec<git_config::GitConfigEntry>, String> {
    tokio::task::spawn_blocking(move || git_config::read(repo_path.as_deref(), &scope))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_git_identity(
    repo_path: Option<String>,
    scope: String,
    name: String,
    email: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        git_config::save_identity(repo_path.as_deref(), &scope, &name, &email)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_git_config_value(
    repo_path: Option<String>,
    scope: String,
    key: String,
    value: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        git_config::set_value(repo_path.as_deref(), &scope, &key, &value)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn remove_git_config_value(
    repo_path: Option<String>,
    scope: String,
    key: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        git_config::remove_value(repo_path.as_deref(), &scope, &key)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn create_branch(repo_path: String, branch_name: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || view_models::branch::create(&repo_path, &branch_name))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn switch_branch(repo_path: String, branch_name: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || view_models::branch::switch(&repo_path, &branch_name))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn merge_branch(repo_path: String, branch_name: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || view_models::branch::merge(&repo_path, &branch_name))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn rebase_branch(repo_path: String, upstream_name: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || view_models::branch::rebase(&repo_path, &upstream_name))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn fetch_remotes(repo_path: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || remote::fetch_all(&repo_path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn pull_remote(repo_path: String) -> Result<(Vec<String>, String), String> {
    tokio::task::spawn_blocking(move || remote::pull(&repo_path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn stage_file(
    repo_path: String,
    path_key: String,
    expected_token: String,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || changes::stage_file(&repo_path, &path_key, &expected_token))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn unstage_file(
    repo_path: String,
    path_key: String,
    expected_token: String,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        changes::unstage_file(&repo_path, &path_key, &expected_token)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn apply_hunks(
    repo_path: String,
    path_key: String,
    expected_token: String,
    kind: String,
    selected_hunks: Vec<usize>,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        changes::apply_hunks(
            &repo_path,
            &path_key,
            &expected_token,
            &kind,
            &selected_hunks,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn discard_file(
    repo_path: String,
    path_key: String,
    expected_token: String,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        changes::discard_file(&repo_path, &path_key, &expected_token)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn discard_hunks(
    repo_path: String,
    path_key: String,
    expected_token: String,
    selected_hunks: Vec<usize>,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        changes::discard_hunks(&repo_path, &path_key, &expected_token, &selected_hunks)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn create_commit(repo_path: String, message: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || changes::create_commit(&repo_path, &message))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn apply_lines(
    repo_path: String,
    path_key: String,
    expected_token: String,
    operation: String,
    selected_lines: Vec<changes::DiffLineSelection>,
) -> Result<ChangeSnapshot, String> {
    tokio::task::spawn_blocking(move || {
        changes::apply_lines(
            &repo_path,
            &path_key,
            &expected_token,
            &operation,
            &selected_lines,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

fn extract_repo_name(url: &str) -> Option<String> {
    let url = url.trim_end_matches(".git"); // Usuń ".git" na końcu, jeśli istnieje
    let parts: Vec<&str> = url.rsplit('/').collect(); // Podziel URL od końca

    parts.first().map(|s| s.to_string()) // Pobierz ostatni element, jeśli istnieje
}

#[tauri::command]
async fn git_init(
    state: State<'_, Arc<Mutex<git::GitGate>>>,
    repo_path: String,
) -> Result<(), String> {
    let mut git_gate = state.lock().await;
    git_gate.path = repo_path;
    git_gate.init()?;
    git_gate.refresh()
}

#[tauri::command]
async fn git_clone(
    state: State<'_, Arc<Mutex<git::GitGate>>>,
    repo_path: String,
    url: String,
) -> Result<String, String> {
    let mut git_gate = state.lock().await;
    let repo_name = extract_repo_name(&url)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Adres repozytorium nie zawiera nazwy katalogu".to_string())?;
    git_gate.path = std::path::Path::new(&repo_path)
        .join(repo_name)
        .to_string_lossy()
        .into_owned();
    git_gate.url = url;
    git_gate.clone()?;
    git_gate.refresh()?;
    Ok(git_gate.path.clone())
}

#[cfg_attr(
    mobile,
    tauri::mobile_entry_point,
    tauri::tauri_plugin_dialog,
    tauri::tauri_plugin_fs
)]
pub fn run() {
    let git_gate = Arc::new(Mutex::new(git::GitGate::new()));

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(git_gate.clone())
        .invoke_handler(tauri::generate_handler![
            get_git_log,
            get_remote_branches,
            get_local_branches,
            get_current_branch,
            get_working_tree_changes,
            get_git_config,
            save_git_identity,
            set_git_config_value,
            remove_git_config_value,
            create_branch,
            switch_branch,
            merge_branch,
            rebase_branch,
            fetch_remotes,
            pull_remote,
            stage_file,
            unstage_file,
            apply_hunks,
            discard_file,
            discard_hunks,
            create_commit,
            apply_lines,
            git_init,
            git_clone
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
