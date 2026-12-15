use git2::{
    ApplyLocation, ApplyOptions, Delta, Diff, DiffFormat, DiffOptions, ErrorClass, ErrorCode,
    ObjectType, Oid, Repository,
};
use serde::{Deserialize, Serialize};
use std::path::{Component, PathBuf};

#[derive(Serialize, Default)]
pub struct ChangeSnapshot {
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub conflicts: Vec<String>,
    pub conflict_keys: Vec<String>,
}

#[derive(Serialize)]
pub struct FileChange {
    pub path: String,
    pub path_key: String,
    pub old_path: Option<String>,
    pub old_path_key: Option<String>,
    pub snapshot_token: String,
    pub status: String,
    pub binary: bool,
    pub hunks: Vec<DiffHunk>,
    #[serde(skip)]
    snapshot_material: Vec<u8>,
}

#[derive(Serialize)]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLineView>,
}

#[derive(Serialize)]
pub struct DiffLineView {
    pub origin: char,
    pub content: String,
    pub old_lineno: Option<u32>,
    pub new_lineno: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLineSelection {
    pub hunk_index: usize,
    pub line_index: usize,
}

struct RawDiffLine {
    origin: char,
    content: Vec<u8>,
}

struct RawDiffHunk {
    old_start: u32,
    new_start: u32,
    lines: Vec<RawDiffLine>,
}

pub fn load(repo_path: &str) -> Result<ChangeSnapshot, String> {
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let head_tree = match repo.head() {
        Ok(head) => Some(head.peel_to_tree().map_err(|error| error.to_string())?),
        Err(error) if crate::git::is_unborn_head(&repo, &error) => None,
        Err(error) => return Err(error.to_string()),
    };

    let mut staged_options = DiffOptions::new();
    staged_options
        .include_untracked(false)
        .include_typechange(true);
    let mut staged_diff = repo
        .diff_tree_to_index(head_tree.as_ref(), None, Some(&mut staged_options))
        .map_err(|error| error.to_string())?;
    staged_diff
        .find_similar(None)
        .map_err(|error| error.to_string())?;
    let staged = collect_diff(&staged_diff)?;

    let mut worktree_options = DiffOptions::new();
    worktree_options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .include_typechange(true);
    let mut worktree_diff = repo
        .diff_index_to_workdir(None, Some(&mut worktree_options))
        .map_err(|error| error.to_string())?;
    worktree_diff
        .find_similar(None)
        .map_err(|error| error.to_string())?;
    let unstaged = collect_diff(&worktree_diff)?;

    let index = repo.index().map_err(|error| error.to_string())?;
    let mut conflicts = Vec::new();
    let mut conflict_keys = Vec::new();
    for conflict in index.conflicts().map_err(|error| error.to_string())? {
        let conflict = conflict.map_err(|error| error.to_string())?;
        if let Some(entry) = conflict.our.or(conflict.their).or(conflict.ancestor) {
            conflicts.push(String::from_utf8_lossy(&entry.path).into_owned());
            conflict_keys.push(hex_encode(&entry.path));
        }
    }

    Ok(ChangeSnapshot {
        staged,
        unstaged,
        conflicts,
        conflict_keys,
    })
}

pub fn stage_file(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
) -> Result<ChangeSnapshot, String> {
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let file = snapshot
        .unstaged
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana pliku jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if snapshot
        .conflict_keys
        .iter()
        .any(|key| key == path_key || file.old_path_key.as_deref() == Some(key.as_str()))
    {
        return Err(
            "Nie można stage'ować pliku będącego w konflikcie. Najpierw rozwiąż konflikt."
                .to_string(),
        );
    }

    let path = path_from_key(path_key)?;
    let old_path = file
        .old_path_key
        .as_deref()
        .map(path_from_key)
        .transpose()?;
    let mut index = repo.index().map_err(|error| error.to_string())?;
    if let Some(old_path) = old_path.as_deref() {
        index
            .remove_path(old_path)
            .map_err(|error| error.to_string())?;
    }
    if file.status == "deleted" {
        index
            .remove_path(&path)
            .map_err(|error| error.to_string())?;
    } else {
        index.add_path(&path).map_err(|error| error.to_string())?;
    }
    index.write().map_err(|error| error.to_string())?;
    load(repo_path)
}

pub fn unstage_file(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
) -> Result<ChangeSnapshot, String> {
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let file = snapshot
        .staged
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana pliku jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if snapshot
        .conflict_keys
        .iter()
        .any(|key| key == path_key || file.old_path_key.as_deref() == Some(key.as_str()))
    {
        return Err("Nie można unstage'ować pliku będącego w konflikcie.".to_string());
    }

    let mut paths = vec![path_from_key(path_key)?];
    if let Some(old_path_key) = file.old_path_key.as_deref() {
        paths.push(path_from_key(old_path_key)?);
    }
    let head = match repo.head() {
        Ok(head) => Some(
            head.peel(ObjectType::Commit)
                .map_err(|error| error.to_string())?,
        ),
        Err(error) if crate::git::is_unborn_head(&repo, &error) => None,
        Err(error) => return Err(error.to_string()),
    };
    repo.reset_default(head.as_ref(), paths)
        .map_err(|error| error.to_string())?;
    load(repo_path)
}

pub fn apply_hunks(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
    kind: &str,
    selected_hunks: &[usize],
) -> Result<ChangeSnapshot, String> {
    if selected_hunks.is_empty() {
        return Err("Wybierz co najmniej jeden hunk.".to_string());
    }
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let (files, location) = match kind {
        "unstaged" => (&snapshot.unstaged, ApplyLocation::Index),
        "staged" => (&snapshot.staged, ApplyLocation::Index),
        _ => return Err("Nieprawidłowy typ zmian.".to_string()),
    };
    let file = files
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if file.binary
        || matches!(
            file.status.as_str(),
            "added" | "deleted" | "renamed" | "copied" | "typechanged"
        )
    {
        return Err("Częściowa operacja nie jest dostępna dla pliku binarnego, nowego, usuniętego, przemianowanego, skopiowanego ani zmienionego typu.".to_string());
    }
    if selected_hunks
        .iter()
        .any(|index| *index >= file.hunks.len())
    {
        return Err("Wybrany hunk jest nieaktualny. Odśwież repozytorium.".to_string());
    }
    if snapshot.conflict_keys.iter().any(|key| key == path_key) {
        return Err("Nie można modyfikować fragmentu pliku będącego w konflikcie.".to_string());
    }

    let path = path_from_key(path_key)?;
    let head_tree = match repo.head() {
        Ok(head) => Some(head.peel_to_tree().map_err(|error| error.to_string())?),
        Err(error) if crate::git::is_unborn_head(&repo, &error) => None,
        Err(error) => return Err(error.to_string()),
    };
    let diff = if kind == "staged" {
        let mut check_options = DiffOptions::new();
        check_options.pathspec(&path);
        let current = repo
            .diff_tree_to_index(head_tree.as_ref(), None, Some(&mut check_options))
            .map_err(|error| error.to_string())?;
        verify_diff_token(&current, path_key, expected_token)?;

        let mut reverse_options = DiffOptions::new();
        reverse_options.pathspec(&path).reverse(true);
        repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut reverse_options))
    } else {
        let mut options = DiffOptions::new();
        options.pathspec(&path);
        let current = repo
            .diff_index_to_workdir(None, Some(&mut options))
            .map_err(|error| error.to_string())?;
        verify_diff_token(&current, path_key, expected_token)?;
        Ok(current)
    }
    .map_err(|error| error.to_string())?;
    let mut hunk_index = 0usize;
    let selected = selected_hunks.to_vec();
    let mut apply_options = ApplyOptions::new();
    apply_options.hunk_callback(move |_| {
        let include = selected.contains(&hunk_index);
        hunk_index += 1;
        include
    });
    repo.apply(&diff, location, Some(&mut apply_options))
        .map_err(|error| error.to_string())?;
    load(repo_path)
}

pub fn discard_file(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
) -> Result<ChangeSnapshot, String> {
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let file = snapshot
        .unstaged
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if snapshot
        .conflict_keys
        .iter()
        .any(|key| key == path_key || file.old_path_key.as_deref() == Some(key.as_str()))
    {
        return Err("Nie można odrzucić zmian pliku będącego w konflikcie.".to_string());
    }
    let current_snapshot = load(repo_path)?;
    let current_file = current_snapshot
        .unstaged
        .iter()
        .find(|current| current.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana pliku jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(current_file, expected_token)?;
    let path = path_from_key(path_key)?;
    if file.status == "added" {
        let absolute = repo
            .workdir()
            .ok_or_else(|| "Repozytorium nie ma working tree".to_string())?
            .join(&path);
        std::fs::remove_file(absolute).map_err(|error| error.to_string())?;
    } else if file.status == "renamed" {
        let old_path_key = file
            .old_path_key
            .as_deref()
            .ok_or_else(|| "Nie znaleziono pierwotnej ścieżki zmiany nazwy.".to_string())?;
        let old_path = path_from_key(old_path_key)?;
        let mut index = repo.index().map_err(|error| error.to_string())?;
        if index.get_path(&path, 0).is_some() {
            return Err(
                "Nie można bezpiecznie odrzucić zmiany nazwy: nowa ścieżka jest już w indexie."
                    .to_string(),
            );
        }
        let mut checkout = git2::build::CheckoutBuilder::new();
        checkout.force().path(&old_path);
        repo.checkout_index(Some(&mut index), Some(&mut checkout))
            .map_err(|error| error.to_string())?;
        let absolute = repo
            .workdir()
            .ok_or_else(|| "Repozytorium nie ma working tree".to_string())?
            .join(&path);
        std::fs::remove_file(absolute).map_err(|error| error.to_string())?;
    } else {
        let mut checkout = git2::build::CheckoutBuilder::new();
        checkout.force().path(&path);
        repo.checkout_index(None, Some(&mut checkout))
            .map_err(|error| error.to_string())?;
    }
    load(repo_path)
}

pub fn discard_hunks(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
    selected_hunks: &[usize],
) -> Result<ChangeSnapshot, String> {
    if selected_hunks.is_empty() {
        return Err("Wybierz co najmniej jeden hunk.".to_string());
    }
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let file = snapshot
        .unstaged
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if file.binary
        || matches!(
            file.status.as_str(),
            "added" | "deleted" | "renamed" | "copied" | "typechanged"
        )
    {
        return Err("Częściowe odrzucanie nie jest dostępne dla pliku binarnego, nowego, usuniętego, przemianowanego, skopiowanego ani zmienionego typu.".to_string());
    }
    if selected_hunks
        .iter()
        .any(|index| *index >= file.hunks.len())
    {
        return Err("Wybrany hunk jest nieaktualny. Odśwież repozytorium.".to_string());
    }
    if snapshot.conflict_keys.iter().any(|key| key == path_key) {
        return Err("Nie można odrzucić hunku pliku będącego w konflikcie.".to_string());
    }
    let path = path_from_key(path_key)?;
    let mut check_options = DiffOptions::new();
    check_options.pathspec(&path);
    let current_diff = repo
        .diff_index_to_workdir(None, Some(&mut check_options))
        .map_err(|error| error.to_string())?;
    verify_diff_token(&current_diff, path_key, expected_token)?;
    let mut reverse_options = DiffOptions::new();
    reverse_options.pathspec(&path).reverse(true);
    let diff = repo
        .diff_index_to_workdir(None, Some(&mut reverse_options))
        .map_err(|error| error.to_string())?;
    let mut hunk_index = 0usize;
    let selected = selected_hunks.to_vec();
    let mut apply_options = ApplyOptions::new();
    apply_options.hunk_callback(move |_| {
        let include = selected.contains(&hunk_index);
        hunk_index += 1;
        include
    });
    repo.apply(&diff, ApplyLocation::WorkDir, Some(&mut apply_options))
        .map_err(|error| error.to_string())?;
    load(repo_path)
}

pub fn create_commit(repo_path: &str, message: &str) -> Result<(), String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("Wpisz opis commita.".to_string());
    }
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let mut index = repo.index().map_err(|error| error.to_string())?;
    if index.has_conflicts() {
        return Err(
            "Nie można utworzyć commita, dopóki repozytorium zawiera konflikty.".to_string(),
        );
    }
    let tree_id = index.write_tree().map_err(|error| error.to_string())?;
    let parent = match repo.head() {
        Ok(head) => Some(head.peel_to_commit().map_err(|error| error.to_string())?),
        Err(error) if crate::git::is_unborn_head(&repo, &error) => None,
        Err(error) => return Err(error.to_string()),
    };
    if parent
        .as_ref()
        .is_some_and(|parent| parent.tree_id() == tree_id)
        || (parent.is_none() && index.is_empty())
    {
        return Err("Nie ma zmian staged do zatwierdzenia.".to_string());
    }
    let tree = repo.find_tree(tree_id).map_err(|error| error.to_string())?;
    let signature = repo.signature().map_err(|error| {
        if error.class() == ErrorClass::Config && error.code() == ErrorCode::NotFound {
            "Git author identity is not configured. In this repository, run: git config user.name \"Your Name\" && git config user.email \"you@example.com\". Then retry the commit.".to_string()
        }
        else {
            error.to_string()
        }
    })?;
    let parents = parent.iter().collect::<Vec<_>>();
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn apply_lines(
    repo_path: &str,
    path_key: &str,
    expected_token: &str,
    operation: &str,
    selected_lines: &[DiffLineSelection],
) -> Result<ChangeSnapshot, String> {
    if selected_lines.is_empty() {
        return Err("Wybierz co najmniej jedną zmienioną linię.".to_string());
    }
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let snapshot = load(repo_path)?;
    let (files, reverse, target_worktree) = match operation {
        "stage" => (&snapshot.unstaged, false, false),
        "unstage" => (&snapshot.staged, true, false),
        "discard" => (&snapshot.unstaged, true, true),
        _ => return Err("Nieprawidłowa operacja linii.".to_string()),
    };
    let file = files
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if file.binary
        || matches!(
            file.status.as_str(),
            "added" | "deleted" | "renamed" | "copied" | "typechanged"
        )
    {
        return Err("Operacje na liniach wymagają zmodyfikowanego, tekstowego pliku o niezmienionej nazwie.".to_string());
    }
    if snapshot.conflict_keys.iter().any(|key| key == path_key) {
        return Err("Nie można modyfikować linii pliku będącego w konflikcie.".to_string());
    }
    let path = path_from_key(path_key)?;
    let mut options = DiffOptions::new();
    options.pathspec(&path);
    let head_tree = if operation == "unstage" {
        match repo.head() {
            Ok(head) => Some(head.peel_to_tree().map_err(|error| error.to_string())?),
            Err(error) if crate::git::is_unborn_head(&repo, &error) => None,
            Err(error) => return Err(error.to_string()),
        }
    } else {
        None
    };
    let diff = if operation == "unstage" {
        repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut options))
    } else {
        repo.diff_index_to_workdir(None, Some(&mut options))
    }
    .map_err(|error| error.to_string())?;
    verify_diff_token(&diff, path_key, expected_token)?;
    let raw_hunks = collect_raw_hunks(&diff)?;
    let selected = selected_lines
        .iter()
        .map(|line| (line.hunk_index, line.line_index))
        .collect::<std::collections::HashSet<_>>();
    for (hunk_index, line_index) in &selected {
        let line = raw_hunks
            .get(*hunk_index)
            .and_then(|hunk| hunk.lines.get(*line_index))
            .ok_or_else(|| "Wybrana linia jest nieaktualna. Odśwież repozytorium.".to_string())?;
        if !matches!(line.origin, '+' | '-') {
            return Err("Można wybierać tylko dodane lub usunięte linie.".to_string());
        }
    }
    if raw_hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .any(|line| !matches!(line.origin, ' ' | '+' | '-'))
    {
        return Err("Częściowa operacja nie obsługuje tego formatu diffu (np. brakującego znaku nowej linii).".to_string());
    }

    let entry = repo
        .index()
        .map_err(|error| error.to_string())?
        .get_path(&path, 0)
        .ok_or_else(|| {
            "Nie znaleziono pliku w indexie. Częściowe operacje wymagają pliku śledzonego."
                .to_string()
        })?;
    let mut worktree_file = None;
    let base = if target_worktree {
        use std::io::Read;
        let absolute = repo
            .workdir()
            .ok_or_else(|| "Repozytorium nie ma working tree".to_string())?
            .join(&path);
        let metadata = std::fs::symlink_metadata(&absolute).map_err(|error| error.to_string())?;
        if !metadata.file_type().is_file() {
            return Err("Discard linii jest dostępny tylko dla zwykłych plików.".to_string());
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&absolute)
            .map_err(|error| error.to_string())?;
        let current_metadata =
            std::fs::symlink_metadata(&absolute).map_err(|error| error.to_string())?;
        if !current_metadata.file_type().is_file() {
            return Err("Plik został podmieniony. Odśwież repozytorium.".to_string());
        }
        let mut content = Vec::new();
        file.read_to_end(&mut content)
            .map_err(|error| error.to_string())?;
        let expected_blob = diff
            .deltas()
            .find_map(|delta| {
                (delta.new_file().path_bytes() == Some(path.as_os_str().as_encoded_bytes()))
                    .then_some(delta.new_file().id())
            })
            .ok_or_else(|| "Plik zmienił się. Odśwież repozytorium.".to_string())?;
        if Oid::hash_object(ObjectType::Blob, &content).map_err(|error| error.to_string())?
            != expected_blob
        {
            return Err(
                "Plik zmienił się od czasu wyświetlenia diffu. Odśwież repozytorium.".to_string(),
            );
        }
        worktree_file = Some(file);
        content
    } else {
        repo.find_blob(entry.id)
            .map_err(|error| error.to_string())?
            .content()
            .to_vec()
    };
    let updated = rebuild_from_selected_lines(&base, &raw_hunks, &selected, reverse)?;
    if target_worktree {
        use std::io::{Read, Seek, SeekFrom, Write};
        let mut file =
            worktree_file.ok_or_else(|| "Nie można otworzyć pliku do modyfikacji.".to_string())?;
        file.seek(SeekFrom::Start(0))
            .map_err(|error| error.to_string())?;
        let mut current_content = Vec::new();
        file.read_to_end(&mut current_content)
            .map_err(|error| error.to_string())?;
        if current_content != base {
            return Err("Plik zmienił się podczas operacji. Odrzucanie anulowano.".to_string());
        }
        file.set_len(0).map_err(|error| error.to_string())?;
        file.seek(SeekFrom::Start(0))
            .map_err(|error| error.to_string())?;
        file.write_all(&updated)
            .map_err(|error| error.to_string())?;
    } else {
        let mut index = repo.index().map_err(|error| error.to_string())?;
        index
            .add_frombuffer(&entry, &updated)
            .map_err(|error| error.to_string())?;
        index.write().map_err(|error| error.to_string())?;
    }
    load(repo_path)
}

fn collect_raw_hunks(diff: &Diff<'_>) -> Result<Vec<RawDiffHunk>, String> {
    let mut hunks: Vec<RawDiffHunk> = Vec::new();
    diff.print(DiffFormat::Patch, |_delta, hunk, line| {
        if line.origin() == 'H' {
            if let Some(hunk) = hunk {
                hunks.push(RawDiffHunk {
                    old_start: hunk.old_start(),
                    new_start: hunk.new_start(),
                    lines: Vec::new(),
                });
            }
        } else if let Some(current) = hunks.last_mut() {
            current.lines.push(RawDiffLine {
                origin: line.origin(),
                content: line.content().to_vec(),
            });
        }
        true
    })
    .map_err(|error| error.to_string())?;
    Ok(hunks)
}

fn verify_diff_token(diff: &Diff<'_>, path_key: &str, expected_token: &str) -> Result<(), String> {
    let files = collect_diff(diff)?;
    let file = files
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| "Diff zmienił się. Odśwież repozytorium i spróbuj ponownie.".to_string())?;
    ensure_snapshot_current(file, expected_token)
}

fn rebuild_from_selected_lines(
    base: &[u8],
    hunks: &[RawDiffHunk],
    selected: &std::collections::HashSet<(usize, usize)>,
    reverse: bool,
) -> Result<Vec<u8>, String> {
    let base_lines = base
        .split_inclusive(|byte| *byte == b'\n')
        .collect::<Vec<_>>();
    let mut output = Vec::with_capacity(base.len());
    let mut cursor = 0usize;

    for (hunk_index, hunk) in hunks.iter().enumerate() {
        let base_start = if reverse {
            hunk.new_start
        } else {
            hunk.old_start
        };
        let start = base_start.saturating_sub(1) as usize;
        if start < cursor || start > base_lines.len() {
            return Err("Diff nie pasuje do aktualnego pliku; odśwież repozytorium.".to_string());
        }
        for line in &base_lines[cursor..start] {
            output.extend_from_slice(line);
        }
        cursor = start;

        for (line_index, line) in hunk.lines.iter().enumerate() {
            let is_selected = selected.contains(&(hunk_index, line_index));
            match (line.origin, reverse, is_selected) {
                (' ', _, _) | ('-', false, false) | ('+', true, false) => {
                    let base_line = base_lines.get(cursor).ok_or_else(|| {
                        "Diff nie pasuje do aktualnego pliku; odśwież repozytorium.".to_string()
                    })?;
                    output.extend_from_slice(base_line);
                    cursor += 1;
                }
                ('-', false, true) | ('+', true, true) => {
                    cursor += 1;
                }
                ('+', false, true) | ('-', true, true) => output.extend_from_slice(&line.content),
                ('+', false, false) | ('-', true, false) => {}
                _ => return Err("Nieobsługiwany wiersz diffu.".to_string()),
            }
        }
    }
    for line in &base_lines[cursor..] {
        output.extend_from_slice(line);
    }
    Ok(output)
}

fn ensure_snapshot_current(file: &FileChange, expected_token: &str) -> Result<(), String> {
    if file.snapshot_token == expected_token {
        Ok(())
    } else {
        Err(
            "Plik zmienił się od czasu wyświetlenia diffu. Odśwież repozytorium przed operacją."
                .to_string(),
        )
    }
}

fn path_from_key(path_key: &str) -> Result<PathBuf, String> {
    let bytes = hex_decode(path_key)?;
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(&bytes))
    };
    #[cfg(not(unix))]
    let path = PathBuf::from(
        String::from_utf8(bytes)
            .map_err(|_| "Ścieżka pliku nie jest poprawnym UTF-8".to_string())?,
    );

    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("Nieprawidłowa ścieżka pliku w repozytorium".to_string());
    }
    Ok(path)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn hex_decode(value: &str) -> Result<Vec<u8>, String> {
    if value.is_empty() || value.len() % 2 != 0 {
        return Err("Nieprawidłowy identyfikator ścieżki pliku".to_string());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = (pair[0] as char).to_digit(16);
            let low = (pair[1] as char).to_digit(16);
            match (high, low) {
                (Some(high), Some(low)) => Ok(((high << 4) | low) as u8),
                _ => Err("Nieprawidłowy identyfikator ścieżki pliku".to_string()),
            }
        })
        .collect()
}

fn collect_diff(diff: &Diff<'_>) -> Result<Vec<FileChange>, String> {
    let mut files: Vec<FileChange> = Vec::new();
    let mut current_file: Option<usize> = None;
    diff.print(DiffFormat::Patch, |delta, _hunk, line| {
        let origin = line.origin();
        let old_path_bytes = delta.old_file().path_bytes();
        let new_path_bytes = delta.new_file().path_bytes();
        let path_bytes = new_path_bytes.or(old_path_bytes).unwrap_or_default();

        if origin == 'F' {
            let status = delta_status(delta.status());
            let mut snapshot_material = Vec::new();
            append_token_part(&mut snapshot_material, path_bytes);
            append_token_part(&mut snapshot_material, status.as_bytes());
            append_token_part(&mut snapshot_material, delta.old_file().id().as_bytes());
            append_token_part(&mut snapshot_material, delta.new_file().id().as_bytes());
            files.push(FileChange {
                path: String::from_utf8_lossy(path_bytes).into_owned(),
                path_key: hex_encode(path_bytes),
                old_path: old_path_bytes
                    .filter(|old_path| *old_path != path_bytes)
                    .map(|old_path| String::from_utf8_lossy(old_path).into_owned()),
                old_path_key: old_path_bytes
                    .filter(|old_path| *old_path != path_bytes)
                    .map(hex_encode),
                snapshot_token: String::new(),
                status: status.to_owned(),
                binary: delta.new_file().is_binary() || delta.old_file().is_binary(),
                hunks: Vec::new(),
                snapshot_material,
            });
            current_file = Some(files.len() - 1);
            return true;
        }

        let Some(file_index) = current_file else {
            return true;
        };
        files[file_index].snapshot_material.push(origin as u8);
        append_token_part(&mut files[file_index].snapshot_material, line.content());
        if origin == 'B' {
            files[file_index].binary = true;
        } else if origin == 'H' {
            files[file_index].hunks.push(DiffHunk {
                header: String::from_utf8_lossy(line.content())
                    .trim_end()
                    .to_owned(),
                lines: Vec::new(),
            });
        } else if matches!(origin, ' ' | '+' | '-' | '=' | '>' | '<') {
            if let Some(hunk) = files[file_index].hunks.last_mut() {
                hunk.lines.push(DiffLineView {
                    origin,
                    content: String::from_utf8_lossy(line.content())
                        .trim_end_matches('\n')
                        .to_owned(),
                    old_lineno: line.old_lineno(),
                    new_lineno: line.new_lineno(),
                });
            }
        }
        true
    })
    .map_err(|error| error.to_string())?;
    for file in &mut files {
        file.snapshot_token = Oid::hash_object(ObjectType::Blob, &file.snapshot_material)
            .map(|oid| oid.to_string())
            .unwrap_or_default();
        file.snapshot_material.clear();
    }
    Ok(files)
}

fn append_token_part(buffer: &mut Vec<u8>, part: &[u8]) {
    buffer.extend_from_slice(&(part.len() as u64).to_le_bytes());
    buffer.extend_from_slice(part);
}

fn delta_status(status: Delta) -> &'static str {
    match status {
        Delta::Added | Delta::Untracked => "added",
        Delta::Deleted => "deleted",
        Delta::Renamed => "renamed",
        Delta::Copied => "copied",
        Delta::Typechange => "typechanged",
        Delta::Conflicted => "conflicted",
        _ => "modified",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::{IndexAddOption, Signature};
    use std::{
        fs,
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TestRepo(PathBuf);

    impl TestRepo {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("oacommit-git-test-{unique}"));
            fs::create_dir_all(&path).unwrap();
            Repository::init(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }

        fn commit_all(&self, message: &str) {
            let repo = Repository::open(&self.0).unwrap();
            let mut index = repo.index().unwrap();
            index.add_all(["*"], IndexAddOption::DEFAULT, None).unwrap();
            index.write().unwrap();
            let tree_id = index.write_tree().unwrap();
            let tree = repo.find_tree(tree_id).unwrap();
            let signature = Signature::now("Test", "test@example.com").unwrap();
            let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
            let parents = parent.iter().collect::<Vec<_>>();
            repo.commit(
                Some("HEAD"),
                &signature,
                &signature,
                message,
                &tree,
                &parents,
            )
            .unwrap();
        }
    }

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn stage_and_unstage_whole_file_preserves_worktree() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "second\n").unwrap();

        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let staged = stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        assert_eq!(staged.unstaged.len(), 0);
        assert_eq!(staged.staged.len(), 1);
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "second\n"
        );

        let file = &staged.staged[0];
        let unstaged =
            unstage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        assert_eq!(unstaged.staged.len(), 0);
        assert_eq!(unstaged.unstaged.len(), 1);
        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        assert_eq!(
            index.get_path(Path::new("tracked.txt"), 0).unwrap().id,
            repo.revparse_single("HEAD:tracked.txt").unwrap().id()
        );
    }

    #[test]
    fn stage_new_file_then_unstage_removes_only_index_entry() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("new.txt"), "new content\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let staged = stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        assert_eq!(staged.staged.len(), 1);

        let file = &staged.staged[0];
        let unstaged =
            unstage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        assert!(unstaged.staged.is_empty());
        assert_eq!(unstaged.unstaged.len(), 1);
        assert_eq!(
            fs::read_to_string(test_repo.0.join("new.txt")).unwrap(),
            "new content\n"
        );
    }

    #[test]
    fn stale_snapshot_is_rejected_without_changing_index() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "second\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        fs::write(test_repo.0.join("tracked.txt"), "third\n").unwrap();

        assert!(stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).is_err());
        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        assert_eq!(
            index.get_path(Path::new("tracked.txt"), 0).unwrap().id,
            repo.revparse_single("HEAD:tracked.txt").unwrap().id()
        );
    }

    #[test]
    fn stage_selected_hunk_leaves_other_worktree_hunk_unstaged() {
        let test_repo = TestRepo::new();
        let original = (1..=24)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(test_repo.0.join("tracked.txt"), &original).unwrap();
        test_repo.commit_all("base");
        let modified = original
            .replace("line 2\n", "changed 2\n")
            .replace("line 23\n", "changed 23\n");
        fs::write(test_repo.0.join("tracked.txt"), &modified).unwrap();

        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        assert!(file.hunks.len() >= 2);
        let staged = apply_hunks(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "unstaged",
            &[0],
        )
        .unwrap();
        assert!(!staged.staged.is_empty());
        assert!(!staged.unstaged.is_empty());
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            modified
        );

        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        let entry = index.get_path(Path::new("tracked.txt"), 0).unwrap();
        let staged_content =
            String::from_utf8(repo.find_blob(entry.id).unwrap().content().to_vec()).unwrap();
        assert!(staged_content.contains("changed 2\n"));
        assert!(!staged_content.contains("changed 23\n"));
    }

    #[test]
    fn unstage_selected_hunk_preserves_other_staged_change() {
        let test_repo = TestRepo::new();
        let original = (1..=24)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(test_repo.0.join("tracked.txt"), &original).unwrap();
        test_repo.commit_all("base");
        let modified = original
            .replace("line 2\n", "changed 2\n")
            .replace("line 23\n", "changed 23\n");
        fs::write(test_repo.0.join("tracked.txt"), &modified).unwrap();
        let unstaged = load(test_repo.path()).unwrap();
        let file = &unstaged.unstaged[0];
        let staged = stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        let file = &staged.staged[0];
        assert!(file.hunks.len() >= 2);

        let after = apply_hunks(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "staged",
            &[0],
        )
        .unwrap();
        assert!(!after.staged.is_empty());
        assert!(!after.unstaged.is_empty());
        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        let entry = index.get_path(Path::new("tracked.txt"), 0).unwrap();
        let staged_content =
            String::from_utf8(repo.find_blob(entry.id).unwrap().content().to_vec()).unwrap();
        assert!(!staged_content.contains("changed 2\n"));
        assert!(staged_content.contains("changed 23\n"));
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            modified
        );
    }

    #[test]
    fn discard_selected_hunk_preserves_unselected_worktree_hunk() {
        let test_repo = TestRepo::new();
        let original = (1..=24)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(test_repo.0.join("tracked.txt"), &original).unwrap();
        test_repo.commit_all("base");
        let modified = original
            .replace("line 2\n", "changed 2\n")
            .replace("line 23\n", "changed 23\n");
        fs::write(test_repo.0.join("tracked.txt"), &modified).unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];

        let after =
            discard_hunks(test_repo.path(), &file.path_key, &file.snapshot_token, &[0]).unwrap();
        assert_eq!(after.unstaged.len(), 1);
        let content = fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap();
        assert!(content.contains("line 2\n"));
        assert!(content.contains("changed 23\n"));
    }

    #[test]
    fn create_commit_uses_index_and_preserves_later_worktree_edits() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "base\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "staged\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        fs::write(test_repo.0.join("tracked.txt"), "later edit\n").unwrap();

        create_commit(test_repo.path(), "save staged work").unwrap();
        let repo = Repository::open(&test_repo.0).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(head.summary(), Some("save staged work"));
        let committed_blob = repo
            .find_blob(
                head.tree()
                    .unwrap()
                    .get_path(Path::new("tracked.txt"))
                    .unwrap()
                    .id(),
            )
            .unwrap();
        assert_eq!(
            std::str::from_utf8(committed_blob.content()).unwrap(),
            "staged\n"
        );
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "later edit\n"
        );
        assert_eq!(load(test_repo.path()).unwrap().unstaged.len(), 1);
    }

    #[test]
    fn first_commit_in_a_new_repository_creates_the_unborn_head() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("README.md"), "first file\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();

        create_commit(test_repo.path(), "initial commit").unwrap();
        let repo = Repository::open(&test_repo.0).unwrap();
        assert_eq!(
            repo.head().unwrap().peel_to_commit().unwrap().summary(),
            Some("initial commit")
        );
        let mut gate = crate::git::GitGate::new();
        gate.path = test_repo.path().to_owned();
        gate.refresh().unwrap();
        assert_eq!(gate.state.commits.len(), 1);
        let snapshot = load(test_repo.path()).unwrap();
        assert!(snapshot.staged.is_empty());
        assert!(snapshot.unstaged.is_empty());
    }

    fn selection_for(file: &FileChange, origin: char) -> DiffLineSelection {
        for (hunk_index, hunk) in file.hunks.iter().enumerate() {
            if let Some((line_index, _)) = hunk
                .lines
                .iter()
                .enumerate()
                .find(|(_, line)| line.origin == origin)
            {
                return DiffLineSelection {
                    hunk_index,
                    line_index,
                };
            }
        }
        panic!("expected a diff line with origin {origin}");
    }

    #[test]
    fn stage_one_added_line_changes_only_the_index() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "changed\nsecond\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let selection = selection_for(file, '+');

        let after = apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "stage",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "changed\nsecond\n"
        );
        assert_eq!(after.staged.len(), 1);
        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        let entry = index.get_path(Path::new("tracked.txt"), 0).unwrap();
        let staged = std::str::from_utf8(repo.find_blob(entry.id).unwrap().content())
            .unwrap()
            .to_owned();
        assert!(staged.contains("first\n"));
        assert!(staged.contains("changed\n"));
        assert!(after.unstaged.len() > 0);
    }

    #[test]
    fn unstage_one_added_line_changes_only_the_index() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "changed\nsecond\n").unwrap();
        let unstaged = load(test_repo.path()).unwrap();
        let file = &unstaged.unstaged[0];
        stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        let staged = load(test_repo.path()).unwrap();
        let file = &staged.staged[0];
        let selection = selection_for(file, '+');

        apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "unstage",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "changed\nsecond\n"
        );
        let repo = Repository::open(&test_repo.0).unwrap();
        let index = repo.index().unwrap();
        let entry = index.get_path(Path::new("tracked.txt"), 0).unwrap();
        let staged_blob = repo.find_blob(entry.id).unwrap();
        let staged_content = std::str::from_utf8(staged_blob.content()).unwrap();
        assert!(!staged_content.contains("changed\n"));
        assert!(load(test_repo.path()).unwrap().unstaged.len() > 0);
    }

    #[test]
    fn discard_one_added_line_preserves_the_remaining_file() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "changed\nsecond\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let selection = selection_for(file, '+');

        apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "discard",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "second\n"
        );
    }

    #[test]
    fn stage_one_removed_line_only_removes_it_from_index() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "second\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let selection = selection_for(file, '-');

        let after = apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "stage",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "second\n"
        );
        let repo = Repository::open(&test_repo.0).unwrap();
        let entry = repo
            .index()
            .unwrap()
            .get_path(Path::new("tracked.txt"), 0)
            .unwrap();
        let staged_blob = repo.find_blob(entry.id).unwrap();
        assert_eq!(
            std::str::from_utf8(staged_blob.content()).unwrap(),
            "second\n"
        );
        assert!(!after.staged.is_empty());
    }

    #[test]
    fn unstage_one_removed_line_restores_it_to_index_only() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "second\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.staged[0];
        let selection = selection_for(file, '-');

        let after = apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "unstage",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "second\n"
        );
        let repo = Repository::open(&test_repo.0).unwrap();
        let entry = repo
            .index()
            .unwrap()
            .get_path(Path::new("tracked.txt"), 0)
            .unwrap();
        let index_blob = repo.find_blob(entry.id).unwrap();
        assert_eq!(
            std::str::from_utf8(index_blob.content()).unwrap(),
            "first\nsecond\n"
        );
        assert!(!after.staged.iter().any(|file| file.path == "tracked.txt"));
        assert!(!after.unstaged.is_empty());
    }

    #[test]
    fn line_discard_rejects_a_stale_diff_without_touching_the_file() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "changed\nsecond\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let selection = selection_for(file, '+');
        fs::write(test_repo.0.join("tracked.txt"), "external edit\n").unwrap();

        assert!(apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "discard",
            &[selection],
        )
        .is_err());
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "external edit\n"
        );
    }

    #[test]
    fn discard_one_removed_line_restores_only_that_line() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "first\nsecond\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "second\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        let selection = selection_for(file, '-');

        apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "discard",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "first\nsecond\n"
        );
    }

    #[test]
    fn stage_line_in_second_hunk_preserves_first_hunk_and_worktree() {
        let test_repo = TestRepo::new();
        let original = (1..=24)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(test_repo.0.join("tracked.txt"), &original).unwrap();
        test_repo.commit_all("base");
        let modified = original
            .replace("line 2\n", "changed 2\n")
            .replace("line 23\n", "changed 23\n");
        fs::write(test_repo.0.join("tracked.txt"), &modified).unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        assert!(file.hunks.len() >= 2);
        let selection = DiffLineSelection {
            hunk_index: 1,
            line_index: file.hunks[1]
                .lines
                .iter()
                .position(|line| line.origin == '+')
                .unwrap(),
        };

        let after = apply_lines(
            test_repo.path(),
            &file.path_key,
            &file.snapshot_token,
            "stage",
            &[selection],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            modified
        );
        let repo = Repository::open(&test_repo.0).unwrap();
        let entry = repo
            .index()
            .unwrap()
            .get_path(Path::new("tracked.txt"), 0)
            .unwrap();
        let staged_blob = repo.find_blob(entry.id).unwrap();
        let staged_content = std::str::from_utf8(staged_blob.content()).unwrap();
        assert!(staged_content.contains("line 2\n"));
        assert!(staged_content.contains("changed 23\n"));
        assert!(!after.staged.is_empty());
        assert!(!after.unstaged.is_empty());
    }

    #[test]
    fn discard_whole_file_restores_index_content_but_keeps_staged_changes() {
        let test_repo = TestRepo::new();
        fs::write(test_repo.0.join("tracked.txt"), "base\n").unwrap();
        test_repo.commit_all("base");
        fs::write(test_repo.0.join("tracked.txt"), "staged\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];
        stage_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        fs::write(test_repo.0.join("tracked.txt"), "unstaged\n").unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = &snapshot.unstaged[0];

        let after = discard_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        assert!(after.unstaged.is_empty());
        assert_eq!(after.staged.len(), 1);
        assert_eq!(
            fs::read_to_string(test_repo.0.join("tracked.txt")).unwrap(),
            "staged\n"
        );
    }

    #[test]
    fn discard_worktree_rename_restores_old_path_and_removes_new_path() {
        let test_repo = TestRepo::new();
        let original = (1..=12)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(test_repo.0.join("old.txt"), &original).unwrap();
        test_repo.commit_all("base");
        fs::rename(test_repo.0.join("old.txt"), test_repo.0.join("new.txt")).unwrap();
        let snapshot = load(test_repo.path()).unwrap();
        let file = snapshot
            .unstaged
            .iter()
            .find(|file| file.path == "new.txt")
            .unwrap();
        if file.status == "renamed" {
            discard_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
        } else {
            assert_eq!(file.status, "added");
            discard_file(test_repo.path(), &file.path_key, &file.snapshot_token).unwrap();
            let snapshot = load(test_repo.path()).unwrap();
            let deleted = snapshot
                .unstaged
                .iter()
                .find(|file| file.path == "old.txt")
                .unwrap();
            assert_eq!(deleted.status, "deleted");
            discard_file(test_repo.path(), &deleted.path_key, &deleted.snapshot_token).unwrap();
        }
        assert!(!test_repo.0.join("new.txt").exists());
        assert_eq!(
            fs::read_to_string(test_repo.0.join("old.txt")).unwrap(),
            original
        );
    }
}
