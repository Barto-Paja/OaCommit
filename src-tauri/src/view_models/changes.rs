use git2::{
    ApplyLocation, ApplyOptions, Delta, Diff, DiffFormat, DiffOptions, ObjectType, Oid, Repository,
};
use serde::Serialize;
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

pub fn load(repo_path: &str) -> Result<ChangeSnapshot, String> {
    let repo = Repository::open(repo_path).map_err(|error| error.to_string())?;
    let head_tree = match repo.head() {
        Ok(head) => Some(head.peel_to_tree().map_err(|error| error.to_string())?),
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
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
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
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
    let (files, location, reverse) = match kind {
        "unstaged" => (&snapshot.unstaged, ApplyLocation::Index, false),
        "staged" => (&snapshot.staged, ApplyLocation::Index, true),
        _ => return Err("Nieprawidłowy typ zmian.".to_string()),
    };
    let file = files
        .iter()
        .find(|file| file.path_key == path_key)
        .ok_or_else(|| {
            "Zmiana jest nieaktualna. Odśwież repozytorium i spróbuj ponownie.".to_string()
        })?;
    ensure_snapshot_current(file, expected_token)?;
    if file.binary || file.status == "added" || file.status == "deleted" || file.status == "renamed"
    {
        return Err("Częściowa operacja nie jest dostępna dla pliku binarnego, nowego, usuniętego ani zmienionej nazwy.".to_string());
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
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
        Err(error) => return Err(error.to_string()),
    };
    let mut options = DiffOptions::new();
    options.pathspec(&path);
    if reverse {
        options.reverse(true);
    }
    let diff = if kind == "staged" {
        repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut options))
    } else {
        repo.diff_index_to_workdir(None, Some(&mut options))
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
    if snapshot.conflict_keys.iter().any(|key| key == path_key) {
        return Err("Nie można odrzucić zmian pliku będącego w konflikcie.".to_string());
    }
    let path = path_from_key(path_key)?;
    if file.status == "added" {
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
    if file.binary || file.status == "added" || file.status == "deleted" || file.status == "renamed"
    {
        return Err("Częściowe odrzucanie nie jest dostępne dla pliku binarnego, nowego, usuniętego ani zmienionej nazwy.".to_string());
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
    let mut options = DiffOptions::new();
    options.pathspec(&path).reverse(true);
    let diff = repo
        .diff_index_to_workdir(None, Some(&mut options))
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
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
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
    let signature = repo.signature().map_err(|error| error.to_string())?;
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
}
