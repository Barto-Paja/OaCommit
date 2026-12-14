use git2::{Delta, Diff, DiffFormat, DiffOptions, Repository};
use serde::Serialize;

#[derive(Serialize, Default)]
pub struct ChangeSnapshot {
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub conflicts: Vec<String>,
}

#[derive(Serialize)]
pub struct FileChange {
    pub path: String,
    pub status: String,
    pub binary: bool,
    pub hunks: Vec<DiffHunk>,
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
    for conflict in index.conflicts().map_err(|error| error.to_string())? {
        let conflict = conflict.map_err(|error| error.to_string())?;
        if let Some(entry) = conflict.our.or(conflict.their).or(conflict.ancestor) {
            conflicts.push(String::from_utf8_lossy(&entry.path).into_owned());
        }
    }

    Ok(ChangeSnapshot {
        staged,
        unstaged,
        conflicts,
    })
}

fn collect_diff(diff: &Diff<'_>) -> Result<Vec<FileChange>, String> {
    let mut files: Vec<FileChange> = Vec::new();
    let mut current_file: Option<usize> = None;
    diff.print(DiffFormat::Patch, |delta, _hunk, line| {
        let origin = line.origin();
        let path = delta
            .new_file()
            .path()
            .or_else(|| delta.old_file().path())
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();

        if origin == 'F' {
            files.push(FileChange {
                path,
                status: delta_status(delta.status()).to_owned(),
                binary: delta.new_file().is_binary() || delta.old_file().is_binary(),
                hunks: Vec::new(),
            });
            current_file = Some(files.len() - 1);
            return true;
        }

        let Some(file_index) = current_file else {
            return true;
        };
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
    Ok(files)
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
