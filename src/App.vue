<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { watch as watchFileSystem, type UnwatchFn } from "@tauri-apps/plugin-fs";
import "/src/assets/styles.css";
import CloneRepo from "./CloneRepo.vue";

interface CommitView {
  hash: string;
  message: string;
  author: string;
  date: string;
  branches: string[];
  parents: string[];
  is_head: boolean;
  icon: string;
}

interface DiffLineView {
  origin: string;
  content: string;
  old_lineno: number | null;
  new_lineno: number | null;
}

interface DiffHunk {
  header: string;
  lines: DiffLineView[];
}

interface FileChange {
  path: string;
  path_key: string;
  old_path: string | null;
  old_path_key: string | null;
  snapshot_token: string;
  status: string;
  binary: boolean;
  hunks: DiffHunk[];
}

interface ChangeSnapshot {
  staged: FileChange[];
  unstaged: FileChange[];
  conflicts: string[];
  conflict_keys: string[];
}

type ThemeName = "ancient-oak" | "cyber" | "holy-cream";

const availableThemes: ThemeName[] = ["ancient-oak", "cyber", "holy-cream"];
const savedTheme = localStorage.getItem("oacommit.theme");
const initialTheme: ThemeName = availableThemes.includes(savedTheme as ThemeName)
  ? (savedTheme as ThemeName)
  : "ancient-oak";
const selectedTheme = ref<ThemeName>(initialTheme);

watch(
  selectedTheme,
  (theme) => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("oacommit.theme", theme);
  },
  { immediate: true },
);

const selectedCommit = ref<CommitView | null>(null);
const name = ref("");
const commits = ref<CommitView[]>([]);
const local_branches = ref<[string, string][]>([]);
const remote_branches = ref<[string, string][]>([]);
const show_clone_repo_popup = ref(false);
const loading = ref(false);
const refreshing = ref(false);
const watchingRepository = ref(false);
const watcherError = ref("");
const windowFocused = ref(document.hasFocus() && document.visibilityState === "visible");
const errorMessage = ref("");
const operationError = ref("");
const busyFileKey = ref<string | null>(null);
const commitMessage = ref("");
const committing = ref(false);
const selectedLineKeys = ref(new Set<string>());
const changes = ref<ChangeSnapshot>({ staged: [], unstaged: [], conflicts: [], conflict_keys: [] });
const selectedChange = ref<{
  file: FileChange;
  kind: "staged" | "unstaged";
} | null>(null);

let stopWatchingRepository: UnwatchFn | null = null;
let repositoryWatchVersion = 0;
let refreshPending = false;
let refreshInterval: number | null = null;

function stopRefreshPolling() {
  if (refreshInterval !== null) {
    window.clearInterval(refreshInterval);
    refreshInterval = null;
  }
}

function updateRefreshPolling(refreshOnStart = false) {
  windowFocused.value = document.hasFocus() && document.visibilityState === "visible";
  if (!name.value || !windowFocused.value) {
    stopRefreshPolling();
    return;
  }

  if (refreshInterval === null) {
    refreshInterval = window.setInterval(() => {
      void refreshRepository();
    }, 5000);
    if (refreshOnStart) {
      void refreshRepository();
    }
  }
}

function handleWindowFocusChange() {
  const wasFocused = windowFocused.value;
  updateRefreshPolling(!wasFocused);
  if (!windowFocused.value) {
    stopFileSystemWatch();
  }
  else if (!wasFocused && name.value) {
    void startFileSystemWatch(name.value);
  }
}

onMounted(() => {
  window.addEventListener("focus", handleWindowFocusChange);
  window.addEventListener("blur", handleWindowFocusChange);
  document.addEventListener("visibilitychange", handleWindowFocusChange);
  updateRefreshPolling();
});

function stopFileSystemWatch() {
  repositoryWatchVersion += 1;
  stopWatchingRepository?.();
  stopWatchingRepository = null;
}

function stopRepositoryWatch() {
  stopFileSystemWatch();
  stopRefreshPolling();
  watchingRepository.value = false;
  watcherError.value = "";
}

async function startFileSystemWatch(path: string) {
  const version = ++repositoryWatchVersion;
  repositoryWatchVersion = version;
  try {
    const stop = await watchFileSystem(
      path,
      () => {
        if (windowFocused.value && name.value === path) {
          void refreshRepository();
        }
      },
      { recursive: true, delayMs: 600 },
    );
    if (repositoryWatchVersion !== version || name.value !== path) {
      stop();
      return;
    }
    stopWatchingRepository = stop;
    watcherError.value = "";
  }
  catch (error) {
    watcherError.value = String(error);
  }
}

async function watchRepository(path: string) {
  watchingRepository.value = true;
  updateRefreshPolling();
  if (windowFocused.value) {
    await startFileSystemWatch(path);
  }
}

function finishPendingRefresh() {
  if (!refreshPending || loading.value || refreshing.value || committing.value || busyFileKey.value) return;
  refreshPending = false;
  window.setTimeout(() => void refreshRepository(), 0);
}

watch([loading, refreshing, committing, busyFileKey], finishPendingRefresh);

async function loadRepository(path: string) {
  stopRepositoryWatch();
  loading.value = true;
  errorMessage.value = "";
  operationError.value = "";

  try {
    const [nextCommits, nextLocalBranches, nextRemoteBranches, nextChanges] = await Promise.all([
      invoke<CommitView[]>("get_git_log", { repoPath: path }),
      invoke<[string, string][]>("get_local_branches", { repoPath: path }),
      invoke<[string, string][]>("get_remote_branches", { repoPath: path }),
      invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: path }),
    ]);
    name.value = path;
    commits.value = nextCommits;
    local_branches.value = nextLocalBranches;
    remote_branches.value = nextRemoteBranches;
    changes.value = nextChanges;
    selectedChange.value = null;
    selectedCommit.value = null;
    selectedLineKeys.value = new Set();
    await watchRepository(path);
  }
  catch (error) {
    errorMessage.value = String(error);
    commits.value = [];
    local_branches.value = [];
    remote_branches.value = [];
    changes.value = { staged: [], unstaged: [], conflicts: [], conflict_keys: [] };
    selectedChange.value = null;
    selectedCommit.value = null;
  }
  finally {
    loading.value = false;
    finishPendingRefresh();
  }
}

async function refreshRepository() {
  if (!name.value) return;
  if (loading.value || refreshing.value || committing.value || busyFileKey.value) {
    refreshPending = true;
    return;
  }

  const path = name.value;
  refreshing.value = true;
  operationError.value = "";
  try {
    const [nextCommits, nextLocalBranches, nextRemoteBranches, nextChanges] = await Promise.all([
      invoke<CommitView[]>("get_git_log", { repoPath: path }),
      invoke<[string, string][]>("get_local_branches", { repoPath: path }),
      invoke<[string, string][]>("get_remote_branches", { repoPath: path }),
      invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: path }),
    ]);
    if (name.value !== path) return;

    const previousSelection = selectedChange.value;
    const previousCommitHash = selectedCommit.value?.hash;
    commits.value = nextCommits;
    local_branches.value = nextLocalBranches;
    remote_branches.value = nextRemoteBranches;
    changes.value = nextChanges;
    selectedCommit.value = nextCommits.find((commit) => commit.hash === previousCommitHash) ?? null;

    if (previousSelection) {
      const currentFiles = previousSelection.kind === "staged" ? nextChanges.staged : nextChanges.unstaged;
      const currentFile = currentFiles.find((file) => file.path_key === previousSelection.file.path_key);
      if (currentFile?.snapshot_token === previousSelection.file.snapshot_token) {
        selectedChange.value = { file: currentFile, kind: previousSelection.kind };
      }
      else {
        selectedChange.value = null;
        selectedLineKeys.value = new Set();
      }
    }
  }
  catch (error) {
    if (name.value === path) {
      operationError.value = `Refresh failed: ${String(error)}`;
    }
  }
  finally {
    refreshing.value = false;
    finishPendingRefresh();
  }
}

onUnmounted(() => {
  window.removeEventListener("focus", handleWindowFocusChange);
  window.removeEventListener("blur", handleWindowFocusChange);
  document.removeEventListener("visibilitychange", handleWindowFocusChange);
  stopRepositoryWatch();
});

async function createCommit() {
  if (!name.value || !commitMessage.value.trim() || !changes.value.staged.length || committing.value) return;
  committing.value = true;
  operationError.value = "";
  try {
    await invoke("create_commit", { repoPath: name.value, message: commitMessage.value });
    commitMessage.value = "";
    await loadRepository(name.value);
  }
  catch (error) {
    operationError.value = String(error);
  }
  finally {
    committing.value = false;
  }
}

async function updateFileStage(file: FileChange, operation: "stage_file" | "unstage_file") {
  if (!name.value) {
    return;
  }

  busyFileKey.value = file.path_key;
  operationError.value = "";

  try {
    changes.value = await invoke<ChangeSnapshot>(operation, {
      repoPath: name.value,
      pathKey: file.path_key,
      expectedToken: file.snapshot_token,
    });
    selectedChange.value = null;
  }
  catch (error) {
    operationError.value = String(error);
    try {
      changes.value = await invoke<ChangeSnapshot>("get_working_tree_changes", {
        repoPath: name.value,
      });
      selectedChange.value = null;
    }
    catch (refreshError) {
      errorMessage.value = String(refreshError);
    }
  }
  finally {
    busyFileKey.value = null;
  }
}

async function updateHunkStage(hunkIndex: number) {
  if (!name.value || !selectedChange.value) return;
  const { file, kind } = selectedChange.value;
  busyFileKey.value = file.path_key;
  operationError.value = "";
  try {
    changes.value = await invoke<ChangeSnapshot>("apply_hunks", {
      repoPath: name.value,
      pathKey: file.path_key,
      expectedToken: file.snapshot_token,
      kind,
      selectedHunks: [hunkIndex],
    });
    selectedChange.value = null;
  }
  catch (error) {
    operationError.value = String(error);
    try {
      changes.value = await invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: name.value });
      selectedChange.value = null;
    }
    catch (refreshError) {
      errorMessage.value = String(refreshError);
    }
  }
  finally {
    busyFileKey.value = null;
  }
}

function supportsPartialChange(file: FileChange) {
  return !file.binary && !["added", "deleted", "renamed", "copied", "typechanged"].includes(file.status);
}

function selectChange(file: FileChange, kind: "staged" | "unstaged") {
  selectedChange.value = { file, kind };
  selectedLineKeys.value = new Set();
}

function toggleDiffLine(hunkIndex: number, lineIndex: number) {
  const key = `${hunkIndex}:${lineIndex}`;
  const next = new Set(selectedLineKeys.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  selectedLineKeys.value = next;
}

function isDiffLineSelected(hunkIndex: number, lineIndex: number) {
  return selectedLineKeys.value.has(`${hunkIndex}:${lineIndex}`);
}

async function applySelectedLines(operation: "stage" | "unstage" | "discard") {
  if (!name.value || !selectedChange.value || !selectedLineKeys.value.size) return;
  const { file, kind } = selectedChange.value;
  if ((operation === "stage" || operation === "discard") && kind !== "unstaged") return;
  if (operation === "unstage" && kind !== "staged") return;
  if (operation === "discard" && !window.confirm(`Discard the selected lines in ${file.path}? This cannot be undone.`)) return;
  const selectedLines = [...selectedLineKeys.value].map((key) => {
    const [hunkIndex, lineIndex] = key.split(":").map(Number);
    return { hunkIndex, lineIndex };
  });
  busyFileKey.value = file.path_key;
  operationError.value = "";
  try {
    changes.value = await invoke<ChangeSnapshot>("apply_lines", {
      repoPath: name.value,
      pathKey: file.path_key,
      expectedToken: file.snapshot_token,
      operation,
      selectedLines,
    });
    selectedChange.value = null;
    selectedLineKeys.value = new Set();
  }
  catch (error) {
    operationError.value = String(error);
    try {
      changes.value = await invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: name.value });
      selectedChange.value = null;
      selectedLineKeys.value = new Set();
    }
    catch (refreshError) {
      errorMessage.value = String(refreshError);
    }
  }
  finally {
    busyFileKey.value = null;
  }
}

async function discardFile(file: FileChange) {
  if (!name.value || !window.confirm(`Discard all unstaged changes in ${file.path}? This cannot be undone.`)) return;
  busyFileKey.value = file.path_key;
  operationError.value = "";
  try {
    changes.value = await invoke<ChangeSnapshot>("discard_file", {
      repoPath: name.value,
      pathKey: file.path_key,
      expectedToken: file.snapshot_token,
    });
    selectedChange.value = null;
  }
  catch (error) {
    operationError.value = String(error);
    try {
      changes.value = await invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: name.value });
      selectedChange.value = null;
    }
    catch (refreshError) {
      errorMessage.value = String(refreshError);
    }
  }
  finally {
    busyFileKey.value = null;
  }
}

async function discardHunk(hunkIndex: number) {
  if (!name.value || !selectedChange.value || selectedChange.value.kind !== "unstaged") return;
  const { file } = selectedChange.value;
  if (!window.confirm(`Discard this hunk in ${file.path}? This cannot be undone.`)) return;
  busyFileKey.value = file.path_key;
  operationError.value = "";
  try {
    changes.value = await invoke<ChangeSnapshot>("discard_hunks", {
      repoPath: name.value,
      pathKey: file.path_key,
      expectedToken: file.snapshot_token,
      selectedHunks: [hunkIndex],
    });
    selectedChange.value = null;
  }
  catch (error) {
    operationError.value = String(error);
    try {
      changes.value = await invoke<ChangeSnapshot>("get_working_tree_changes", { repoPath: name.value });
      selectedChange.value = null;
    }
    catch (refreshError) {
      errorMessage.value = String(refreshError);
    }
  }
  finally {
    busyFileKey.value = null;
  }
}

async function get_git_log() {
  const path = await open({
    directory: true,
    multiple: false,
  });

  if (path) {
    await loadRepository(path);
  }
}

async function git_init() {
  const path = await open({
    directory: true,
    multiple: false,
  });

  if (!path) {
    return;
  }

  try {
    await invoke("git_init", { repoPath: path });
    await loadRepository(path);
  }
  catch (error) {
    console.error("Błąd:", error);
  }
}
</script>

<template>
  <main class="app-shell">
    <header class="topbar">
      <div class="brand-lockup">
        <div class="brand-mark" aria-hidden="true">OA</div>
        <div>
          <div class="brand-name">OaCommit</div>
          <div class="brand-caption">LOCAL GIT WORKSPACE</div>
        </div>
      </div>

      <div class="repository-indicator" :title="name || 'No repository open'">
        <span class="connection-dot" />
        <span class="repository-path">{{ name || 'No repository open' }}</span>
      </div>

      <nav class="toolbar" aria-label="Repository actions">
        <button class="action-button" :disabled="loading" @click="get_git_log">
          <span class="button-symbol">↗</span> Open
        </button>
        <button class="action-button" :disabled="loading" @click="git_init">
          <span class="button-symbol">＋</span> Init
        </button>
        <button class="action-button action-primary" :disabled="loading" @click="show_clone_repo_popup = true">
          <span class="button-symbol">⇩</span> Clone
        </button>
      </nav>

      <label class="theme-picker">
        <span>THEME</span>
        <select v-model="selectedTheme" aria-label="Choose theme">
          <option value="ancient-oak">Ancient Oak</option>
          <option value="cyber">Cyber</option>
          <option value="holy-cream">Holy Cream</option>
        </select>
      </label>
    </header>

    <div class="workspace">
      <aside class="branch-sidebar">
        <div class="sidebar-heading">
          <span class="eyebrow">REPOSITORY</span>
          <h2>Branches</h2>
        </div>

        <section class="branch-group">
          <h3><span class="branch-group-icon local-icon">⌁</span> Local <span>{{ local_branches.length }}</span></h3>
          <div v-if="!local_branches.length" class="sidebar-empty">No local branches</div>
          <div v-for="branch in local_branches" :key="branch[1]" class="branch-item" :title="branch[1]">
            <span class="branch-dot" />
            <span class="branch-name">{{ branch[1] }}</span>
          </div>
        </section>

        <section class="branch-group">
          <h3><span class="branch-group-icon remote-icon">◎</span> Remote <span>{{ remote_branches.length }}</span></h3>
          <div v-if="!remote_branches.length" class="sidebar-empty">No remote branches</div>
          <div v-for="branch in remote_branches" :key="branch[1]" class="branch-item remote-branch" :title="branch[1]">
            <span class="branch-dot" />
            <span class="branch-name">{{ branch[1] }}</span>
          </div>
        </section>

        <div class="sidebar-footer">
          <span class="status-pulse" /> Git repository
        </div>
      </aside>

      <section class="main-panel">
        <div v-if="loading" class="state-card" role="status">
          <span class="loading-mark" />
          <div><strong>Reading repository</strong><p>Loading history and working tree changes…</p></div>
        </div>
        <div v-else-if="errorMessage" class="state-card error-card" role="alert">
          <span class="state-icon">!</span>
          <div><strong>Could not open repository</strong><p>{{ errorMessage }}</p></div>
        </div>
        <div v-else-if="!name" class="welcome-card">
          <div class="welcome-mark" aria-hidden="true">&lt;/&gt;</div>
          <span class="eyebrow">READY WHEN YOU ARE</span>
          <h1>Open a repository</h1>
          <p>Review your history, branches, and working tree in one place.</p>
          <button class="action-button action-primary" @click="get_git_log">Choose local repository</button>
        </div>
        <template v-else>
          <div v-if="operationError" class="operation-error" role="alert">
            <span>!</span> {{ operationError }}
          </div>
          <section class="content-panel changes-panel" aria-label="Working tree changes">
            <div class="panel-heading">
              <div>
                <span class="eyebrow">WORKING TREE</span>
                <h1>Changes</h1>
              </div>
              <div class="panel-heading-actions">
                <span class="change-total">{{ changes.staged.length + changes.unstaged.length }} files</span>
                <span
                  class="watch-status"
                  :class="{ 'watch-status-active': watchingRepository }"
                  :title="watcherError ? `Filesystem notifications unavailable; focused-window polling remains active: ${watcherError}` : 'Auto refresh runs while this window is visible and focused.'"
                >
                  {{ !watchingRepository ? 'Manual refresh' : !windowFocused ? 'Auto refresh paused in background' : watcherError ? 'Auto refresh · polling' : 'Auto refresh · 5s when focused' }}
                </span>
                <button class="refresh-button" :disabled="refreshing || loading" @click="refreshRepository">
                  {{ refreshing ? 'Refreshing…' : 'Refresh' }}
                </button>
              </div>
            </div>

            <div class="change-columns">
              <div class="change-list">
                <div class="change-section-heading">
                  <h2><span class="section-indicator staged-indicator" /> Staged</h2>
                  <span>{{ changes.staged.length }}</span>
                </div>
                <div v-for="file in changes.staged" :key="`staged-${file.path_key}`" class="change-row">
                  <button
                    class="change-file"
                    :class="{ selected: selectedChange?.file === file && selectedChange.kind === 'staged' }"
                    @click="selectChange(file, 'staged')"
                  >
                    <span class="file-status" :class="`status-${file.status}`">{{ file.status.slice(0, 1).toUpperCase() }}</span>
                    <span class="file-path" :title="file.path">{{ file.path }}</span>
                  </button>
                  <button
                    class="file-action"
                    :disabled="busyFileKey !== null"
                    @click.stop="updateFileStage(file, 'unstage_file')"
                  >
                    {{ busyFileKey === file.path_key ? '…' : 'Unstage' }}
                  </button>
                </div>
                <div v-if="!changes.staged.length" class="list-empty">Nothing staged</div>

                <div class="change-section-heading unstaged-heading">
                  <h2><span class="section-indicator unstaged-indicator" /> Unstaged</h2>
                  <span>{{ changes.unstaged.length }}</span>
                </div>
                <div v-for="file in changes.unstaged" :key="`unstaged-${file.path_key}`" class="change-row">
                  <button
                    class="change-file"
                    :class="{ selected: selectedChange?.file === file && selectedChange.kind === 'unstaged' }"
                    @click="selectChange(file, 'unstaged')"
                  >
                    <span class="file-status" :class="`status-${file.status}`">{{ file.status.slice(0, 1).toUpperCase() }}</span>
                    <span class="file-path" :title="file.path">{{ file.path }}</span>
                  </button>
                  <button
                    class="file-action"
                    :disabled="busyFileKey !== null"
                    @click.stop="updateFileStage(file, 'stage_file')"
                  >
                    {{ busyFileKey === file.path_key ? '…' : 'Stage' }}
                  </button>
                  <button
                    class="file-action destructive-action"
                    :disabled="busyFileKey !== null"
                    @click.stop="discardFile(file)"
                  >Discard</button>
                </div>
                <div v-if="!changes.unstaged.length" class="list-empty">Nothing unstaged</div>

                <div v-for="path in changes.conflicts" :key="path" class="conflict-item">Conflict · {{ path }}</div>
                <div v-if="!changes.staged.length && !changes.unstaged.length && !changes.conflicts.length" class="clean-state">
                  <span>✓</span> Working tree clean
                </div>
              </div>

              <div class="diff-view" :class="{ 'diff-placeholder': !selectedChange }">
                <template v-if="selectedChange">
                  <div class="diff-heading">
                    <div>
                      <span class="eyebrow">{{ selectedChange.kind === 'staged' ? 'INDEX → HEAD' : 'WORKING TREE' }}</span>
                      <h2>{{ selectedChange.file.path }}</h2>
                    </div>
                    <span class="file-status" :class="`status-${selectedChange.file.status}`">{{ selectedChange.file.status }}</span>
                  </div>
                  <p v-if="selectedChange.file.binary" class="binary-note">Binary file · text diff unavailable</p>
                  <div v-if="selectedLineKeys.size && supportsPartialChange(selectedChange.file)" class="line-actions">
                    <span>{{ selectedLineKeys.size }} selected lines</span>
                    <button v-if="selectedChange.kind === 'unstaged'" class="file-action" :disabled="busyFileKey !== null" @click="applySelectedLines('stage')">Stage selected</button>
                    <button v-else class="file-action" :disabled="busyFileKey !== null" @click="applySelectedLines('unstage')">Unstage selected</button>
                    <button v-if="selectedChange.kind === 'unstaged'" class="file-action destructive-action" :disabled="busyFileKey !== null" @click="applySelectedLines('discard')">Discard selected</button>
                  </div>
                  <div v-for="(hunk, hunkIndex) in selectedChange.file.hunks" :key="hunkIndex" class="diff-hunk">
                    <div class="hunk-heading">
                      <pre class="hunk-header">{{ hunk.header }}</pre>
                      <button
                        class="file-action"
                        :disabled="busyFileKey !== null || !supportsPartialChange(selectedChange.file)"
                        @click="updateHunkStage(hunkIndex)"
                      >
                        {{ selectedChange.kind === 'staged' ? 'Unstage hunk' : 'Stage hunk' }}
                      </button>
                      <button
                        v-if="selectedChange.kind === 'unstaged'"
                        class="file-action destructive-action"
                        :disabled="busyFileKey !== null || !supportsPartialChange(selectedChange.file)"
                        @click="discardHunk(hunkIndex)"
                      >Discard hunk</button>
                    </div>
                    <div v-for="(line, lineIndex) in hunk.lines" :key="lineIndex" class="diff-line" :class="`diff-${line.origin === '+' ? 'add' : line.origin === '-' ? 'remove' : 'context'}`">
                      <input
                        v-if="(line.origin === '+' || line.origin === '-') && supportsPartialChange(selectedChange.file)"
                        type="checkbox"
                        class="line-select"
                        :checked="isDiffLineSelected(hunkIndex, lineIndex)"
                        :aria-label="`Select ${line.origin === '+' ? 'added' : 'removed'} line ${line.new_lineno ?? line.old_lineno ?? ''}`"
                        @change="toggleDiffLine(hunkIndex, lineIndex)"
                      />
                      <span v-else class="line-select-spacer" />
                      <span class="line-number">{{ line.old_lineno ?? line.new_lineno ?? '' }}</span>
                      <span class="line-origin">{{ line.origin }}</span>
                      <code>{{ line.content }}</code>
                    </div>
                  </div>
                  <p v-if="!selectedChange.file.binary && !selectedChange.file.hunks.length" class="binary-note">No text hunks available</p>
                </template>
                <div v-else class="diff-empty">
                  <span class="diff-empty-mark">⌁</span>
                  <strong>Select a changed file</strong>
                  <p>Its diff will appear here.</p>
                </div>
              </div>
            </div>
            <form class="commit-form" @submit.prevent="createCommit">
              <label for="commit-message">Commit message</label>
              <textarea
                id="commit-message"
                v-model="commitMessage"
                rows="2"
                placeholder="Describe the staged changes"
              />
              <button
                class="action-button action-primary"
                type="submit"
                :disabled="committing || !changes.staged.length || !commitMessage.trim() || changes.conflicts.length > 0"
              >
                {{ committing ? 'Creating commit…' : `Commit ${changes.staged.length} staged file${changes.staged.length === 1 ? '' : 's'}` }}
              </button>
            </form>
          </section>

          <section class="content-panel history-panel" aria-label="Commit history">
            <div class="panel-heading history-heading">
              <div><span class="eyebrow">REPOSITORY</span><h2>Commit history</h2></div>
              <span class="change-total">{{ commits.length }} commits</span>
            </div>
            <div v-if="!commits.length" class="list-empty history-empty">No commits yet</div>
            <button
              v-for="commit in commits"
              :key="commit.hash"
              class="commit-row"
              :class="{ selected: selectedCommit?.hash === commit.hash }"
              @click="selectedCommit = commit"
            >
              <span class="commit-node" />
              <span class="commit-hash">{{ commit.hash.slice(0, 8) }}</span>
              <span class="commit-message">{{ commit.message }}</span>
              <span class="commit-author">{{ commit.author }}</span>
              <span class="commit-date">{{ commit.date }}</span>
            </button>
          </section>
        </template>
      </section>

      <aside v-if="selectedCommit" class="commit-sidebar">
        <div class="sidebar-heading">
          <span class="eyebrow">COMMIT DETAILS</span>
          <button class="icon-button" aria-label="Close commit details" @click="selectedCommit = null">×</button>
          <h2>{{ selectedCommit.message }}</h2>
        </div>
        <dl class="commit-metadata">
          <dt>Hash</dt><dd>{{ selectedCommit.hash }}</dd>
          <dt>Author</dt><dd>{{ selectedCommit.author }}</dd>
          <dt>Date</dt><dd>{{ selectedCommit.date }}</dd>
        </dl>
      </aside>
    </div>

    <div v-if="show_clone_repo_popup" class="modal-backdrop" @click.self="show_clone_repo_popup = false">
      <section class="clone-dialog" role="dialog" aria-modal="true" aria-label="Clone repository">
        <CloneRepo @close="show_clone_repo_popup = false" />
      </section>
    </div>
  </main>
</template>
<style>
.app-shell {
  min-height: 100vh;
  color: var(--text-primary);
  background:
    radial-gradient(ellipse at 14% 0%, var(--glow-primary), transparent 34rem),
    var(--surface-ground);
}

.topbar {
  min-height: 76px;
  display: flex;
  align-items: center;
  gap: 28px;
  padding: 12px 24px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--surface-topbar);
}

.brand-lockup { display: flex; align-items: center; gap: 12px; min-width: 210px; }
.brand-mark {
  width: 40px;
  height: 40px;
  display: grid;
  place-items: center;
  border: 1px solid var(--accent-primary);
  border-radius: 10px;
  color: var(--accent-primary);
  background: var(--accent-primary-soft);
  box-shadow: 0 0 22px var(--accent-primary-glow), inset 0 0 15px var(--accent-primary-soft);
  font: 700 13px/1 ui-monospace, SFMono-Regular, Consolas, monospace;
  letter-spacing: -0.08em;
}
.brand-name { color: var(--text-primary); font-size: 15px; font-weight: 700; letter-spacing: 0.02em; }
.brand-caption, .eyebrow { color: var(--text-muted); font: 600 10px/1.4 ui-monospace, SFMono-Regular, Consolas, monospace; letter-spacing: 0.14em; }
.repository-indicator {
  min-width: 0;
  max-width: 560px;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 9px 13px;
  border: 1px solid var(--border-subtle);
  border-radius: 7px;
  color: var(--text-secondary);
  background: var(--surface-raised);
}
.connection-dot, .status-pulse { width: 7px; height: 7px; flex: none; border-radius: 50%; background: var(--accent-primary); box-shadow: 0 0 10px var(--accent-primary); }
.repository-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 12px ui-monospace, SFMono-Regular, Consolas, monospace; }
.toolbar { display: flex; align-items: center; gap: 8px; margin-left: auto; }
.theme-picker { display: grid; gap: 3px; min-width: 126px; color: var(--text-muted); font: 600 9px ui-monospace, SFMono-Regular, Consolas, monospace; letter-spacing: 0.12em; }
.theme-picker select { width: 100%; padding: 6px 26px 6px 8px; border: 1px solid var(--border-strong); border-radius: 5px; color: var(--text-primary); background: var(--surface-raised); font: 11px ui-sans-serif, system-ui, sans-serif; letter-spacing: normal; }
.action-button {
  min-height: 36px;
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 0 12px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  color: var(--text-secondary);
  background: var(--surface-raised);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: border-color 140ms ease, color 140ms ease, background 140ms ease;
}
.action-button:hover { border-color: var(--accent-primary); color: var(--text-primary); background: var(--surface-hover); }
.action-button:disabled { opacity: 0.55; cursor: wait; }
.action-button.action-primary { border-color: var(--accent-primary-border); color: var(--accent-primary); background: var(--accent-primary-soft); }
.action-button.action-primary:hover { border-color: var(--accent-primary-hover); color: var(--accent-on-primary); background: var(--accent-primary-hover); }
.button-symbol { color: var(--accent-primary); font-size: 16px; }
.workspace { min-height: calc(100vh - 76px); display: grid; grid-template-columns: 220px minmax(0, 1fr) auto; }
.branch-sidebar, .commit-sidebar { min-width: 0; padding: 22px 14px; background: var(--surface-sidebar); }
.branch-sidebar { border-right: 1px solid var(--border-subtle); display: flex; flex-direction: column; }
.sidebar-heading { position: relative; padding: 0 8px 18px; border-bottom: 1px solid var(--border-subtle); }
.sidebar-heading h2 { margin: 6px 0 0; color: var(--text-primary); font-size: 17px; font-weight: 650; }
.branch-group { padding: 18px 0 4px; }
.branch-group h3, .change-section-heading { display: flex; align-items: center; gap: 8px; margin: 0 8px 8px; color: var(--text-secondary); font-size: 11px; font-weight: 650; text-transform: uppercase; letter-spacing: 0.07em; }
.branch-group h3 > span:last-child, .change-section-heading > span:last-child { margin-left: auto; color: var(--text-muted); font: 11px ui-monospace, SFMono-Regular, Consolas, monospace; }
.branch-group-icon { color: var(--git-branch); font-size: 16px; }
.branch-group-icon.remote-icon { color: var(--accent-secondary); }
.branch-item { min-width: 0; display: flex; align-items: center; gap: 9px; padding: 8px; border-radius: 5px; color: var(--text-secondary); font: 12px ui-monospace, SFMono-Regular, Consolas, monospace; }
.branch-item:hover { color: var(--text-primary); background: var(--surface-hover); }
.branch-dot { width: 6px; height: 6px; flex: none; border-radius: 50%; background: var(--git-branch); }
.remote-branch .branch-dot { background: var(--accent-secondary); }
.branch-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.sidebar-empty { padding: 6px 8px; color: var(--text-muted); font-size: 11px; }
.sidebar-footer { display: flex; align-items: center; gap: 8px; margin-top: auto; padding: 14px 8px 0; border-top: 1px solid var(--border-subtle); color: var(--text-muted); font-size: 11px; }
.main-panel { min-width: 0; padding: 22px; }
.content-panel, .welcome-card, .state-card { border: 1px solid var(--border-subtle); border-radius: 9px; background: var(--surface-card); box-shadow: 0 8px 24px rgba(57, 72, 58, 0.08); }
.changes-panel { overflow: hidden; }
.panel-heading { display: flex; align-items: end; justify-content: space-between; gap: 16px; padding: 16px 18px 13px; border-bottom: 1px solid var(--border-subtle); }
.panel-heading h1, .panel-heading h2 { margin: 4px 0 0; color: var(--text-primary); font-size: 17px; font-weight: 650; }
.panel-heading-actions { display: flex; align-items: center; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
.change-total { padding: 4px 7px; border-radius: 999px; color: var(--git-badge-text); background: var(--git-badge); font: 11px ui-monospace, SFMono-Regular, Consolas, monospace; }
.watch-status { color: var(--text-muted); font-size: 10px; }
.watch-status-active { color: var(--git-success); }
.refresh-button { padding: 5px 9px; border: 1px solid var(--border-subtle); border-radius: 5px; color: var(--text-secondary); background: var(--surface-raised); font-size: 11px; cursor: pointer; }
.refresh-button:hover:not(:disabled) { border-color: var(--accent-primary); color: var(--text-primary); }
.refresh-button:disabled { opacity: 0.6; cursor: wait; }
.change-columns { min-height: 270px; display: grid; grid-template-columns: minmax(210px, 0.8fr) minmax(0, 1.7fr); }
.commit-form { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 7px 12px; align-items: end; padding: 12px 15px; border-top: 1px solid var(--border-subtle); }
.commit-form label { grid-column: 1 / -1; color: var(--text-secondary); font-size: 11px; }
.commit-form textarea { min-width: 0; resize: vertical; padding: 8px 10px; border: 1px solid var(--border-subtle); border-radius: 6px; color: var(--text-primary); background: var(--surface-raised); font-size: 12px; }
.commit-form .action-button { white-space: nowrap; }
.change-list { min-width: 0; padding: 12px 10px; border-right: 1px solid var(--border-subtle); }
.change-section-heading { margin: 3px 4px 7px; padding: 0 4px; text-transform: none; letter-spacing: 0; font-size: 12px; }
.unstaged-heading { margin-top: 19px; }
.section-indicator { width: 7px; height: 7px; border-radius: 2px; }
.staged-indicator { background: var(--accent-primary); box-shadow: 0 0 8px var(--accent-primary-glow); }
.unstaged-indicator { background: var(--git-merge); }
.change-row { display: flex; align-items: center; gap: 4px; }
.change-file { width: 100%; min-width: 0; display: flex; align-items: center; gap: 9px; padding: 8px 7px; border: 1px solid transparent; border-radius: 5px; color: var(--text-secondary); background: transparent; text-align: left; cursor: pointer; }
.change-file:hover, .change-file.selected { border-color: var(--border-subtle); color: var(--text-primary); background: var(--surface-hover); }
.file-action { flex: none; padding: 5px 7px; border: 1px solid var(--border-subtle); border-radius: 5px; color: var(--accent-primary); background: var(--surface-raised); font-size: 10px; cursor: pointer; }
.file-action:hover:not(:disabled) { border-color: var(--accent-primary); background: var(--surface-hover); }
.destructive-action { color: var(--git-error); }
.destructive-action:hover:not(:disabled) { border-color: var(--git-error); }
.file-action:disabled { opacity: 0.55; cursor: wait; }
.file-status { min-width: 24px; flex: none; color: var(--git-success); font: 700 10px ui-monospace, SFMono-Regular, Consolas, monospace; text-transform: uppercase; }
.status-added { color: var(--git-success); }
.status-modified, .status-typechanged { color: var(--git-modified); }
.status-deleted, .status-conflicted { color: var(--git-error); }
.status-renamed, .status-copied { color: var(--git-warning); }
.file-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font: 11px ui-monospace, SFMono-Regular, Consolas, monospace; }
.list-empty { padding: 6px 7px; color: var(--text-muted); font-size: 11px; }
.clean-state { display: flex; align-items: center; gap: 8px; padding: 14px 8px; color: var(--git-success); font-size: 12px; }
.conflict-item { padding: 8px; color: var(--git-error); font-size: 11px; }
.operation-error { display: flex; align-items: flex-start; gap: 9px; margin-bottom: 12px; padding: 10px 12px; border: 1px solid var(--git-error); border-radius: 7px; color: var(--git-error); background: var(--git-error-surface); font-size: 12px; overflow-wrap: anywhere; }
.operation-error span { font-weight: 800; }
.diff-view { min-width: 0; overflow: auto; max-height: 440px; }
.diff-heading { position: sticky; top: 0; z-index: 1; display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 13px 15px; border-bottom: 1px solid var(--border-subtle); background: var(--surface-diff-header); }
.diff-heading h2 { overflow: hidden; margin: 4px 0 0; color: var(--text-primary); font: 12px ui-monospace, SFMono-Regular, Consolas, monospace; text-overflow: ellipsis; white-space: nowrap; }
.diff-heading .file-status { min-width: auto; }
.diff-hunk + .diff-hunk { margin-top: 12px; }
.hunk-heading { display: flex; align-items: center; gap: 8px; padding-right: 7px; background: var(--surface-hunk); }
.hunk-heading .hunk-header { flex: 1; min-width: 0; }
.hunk-header { overflow: hidden; margin: 0; padding: 7px 12px; color: var(--text-secondary); background: var(--surface-hunk); font: 10px ui-monospace, SFMono-Regular, Consolas, monospace; text-overflow: ellipsis; }
.line-actions { position: sticky; top: 0; z-index: 1; display: flex; align-items: center; justify-content: flex-end; gap: 7px; padding: 7px 10px; border-bottom: 1px solid var(--border-subtle); background: var(--surface-diff-header); }
.line-actions span { margin-right: auto; color: var(--text-muted); font-size: 10px; }
.diff-line { min-width: max-content; display: flex; align-items: center; gap: 10px; padding: 2px 12px; color: var(--text-secondary); font: 11px/1.55 ui-monospace, SFMono-Regular, Consolas, monospace; }
.line-select, .line-select-spacer { width: 14px; height: 14px; flex: none; margin: 0; }
.line-select { accent-color: var(--accent-primary); cursor: pointer; }
.diff-line code { color: inherit; font: inherit; white-space: pre; }
.line-number { width: 32px; color: var(--text-muted); text-align: right; user-select: none; }
.line-origin { width: 8px; color: var(--text-muted); text-align: center; user-select: none; }
.diff-add { color: var(--git-success); background: var(--diff-add-bg); }
.diff-add .line-origin { color: var(--git-success); }
.diff-remove { color: var(--git-error); background: var(--diff-remove-bg); }
.diff-remove .line-origin { color: var(--git-error); }
.binary-note { padding: 12px 15px; color: var(--text-muted); font-size: 11px; }
.diff-placeholder { display: grid; place-items: center; }
.diff-empty { padding: 28px; color: var(--text-muted); text-align: center; }
.diff-empty-mark { display: block; margin-bottom: 8px; color: var(--accent-primary); font-size: 26px; }
.diff-empty strong { color: var(--text-secondary); font-size: 12px; }
.diff-empty p { margin: 5px 0; font-size: 11px; }
.history-panel { overflow: hidden; margin-top: 16px; }
.history-heading { align-items: center; }
.commit-row { width: 100%; display: grid; grid-template-columns: 12px 76px minmax(120px, 1fr) minmax(90px, 0.45fr) minmax(120px, 0.55fr); align-items: center; gap: 10px; padding: 10px 18px; border: 0; border-bottom: 1px solid var(--border-subtle); border-radius: 0; color: var(--text-secondary); background: transparent; text-align: left; cursor: pointer; box-shadow: none; }
.commit-row:last-child { border-bottom: 0; }
.commit-row:hover, .commit-row.selected { background: var(--surface-hover); }
.commit-node { width: 8px; height: 8px; border: 2px solid var(--git-branch); border-radius: 50%; box-shadow: 0 0 8px var(--accent-primary-glow); }
.commit-hash { width: fit-content; padding: 3px 5px; border-radius: 4px; color: var(--git-commit-text); background: var(--git-commit); font: 11px ui-monospace, SFMono-Regular, Consolas, monospace; }
.commit-message { overflow: hidden; color: var(--text-primary); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
.commit-author, .commit-date { overflow: hidden; color: var(--text-muted); font: 10px ui-monospace, SFMono-Regular, Consolas, monospace; text-overflow: ellipsis; white-space: nowrap; }
.commit-sidebar { width: 270px; border-left: 1px solid var(--border-subtle); }
.commit-sidebar .sidebar-heading h2 { margin-top: 12px; font-size: 14px; line-height: 1.5; overflow-wrap: anywhere; }
.icon-button { position: absolute; top: -5px; right: 2px; width: 28px; height: 28px; padding: 0; border: 1px solid var(--border-subtle); border-radius: 5px; color: var(--text-muted); background: transparent; font-size: 20px; cursor: pointer; }
.commit-metadata { margin: 16px 8px; }
.commit-metadata dt { margin-top: 14px; color: var(--text-muted); font: 10px ui-monospace, SFMono-Regular, Consolas, monospace; text-transform: uppercase; letter-spacing: 0.08em; }
.commit-metadata dd { margin: 5px 0 0; color: var(--text-secondary); font-size: 12px; overflow-wrap: anywhere; }
.welcome-card { max-width: 620px; margin: 9vh auto; padding: 48px; text-align: center; }
.welcome-mark { width: 54px; height: 54px; display: grid; place-items: center; margin: 0 auto 20px; border: 1px solid var(--accent-primary-border); border-radius: 12px; color: var(--accent-primary); background: var(--accent-primary-soft); font: 700 17px ui-monospace, SFMono-Regular, Consolas, monospace; }
.welcome-card h1 { margin: 8px 0; color: var(--text-primary); font-size: 23px; }
.welcome-card p { margin: 0 0 23px; color: var(--text-muted); font-size: 13px; }
.state-card { max-width: 620px; display: flex; align-items: center; gap: 16px; margin: 9vh auto; padding: 24px; }
.state-card strong { color: var(--text-primary); font-size: 14px; }
.state-card p { margin: 5px 0 0; color: var(--text-muted); font-size: 12px; overflow-wrap: anywhere; }
.state-icon { width: 30px; height: 30px; display: grid; place-items: center; border-radius: 50%; color: var(--git-error); background: var(--git-error-surface); font-weight: 700; }
.loading-mark { width: 25px; height: 25px; border: 2px solid var(--border-strong); border-top-color: var(--accent-primary); border-radius: 50%; animation: spin 0.8s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
.modal-backdrop { position: fixed; inset: 0; z-index: 5; display: grid; place-items: center; padding: 20px; background: rgba(2, 6, 10, 0.78); backdrop-filter: blur(7px); }
.clone-dialog { width: min(460px, 100%); padding: 22px; border: 1px solid var(--border-strong); border-radius: 10px; background: var(--surface-panel); box-shadow: 0 22px 90px rgba(0, 0, 0, 0.55); }

@media (max-width: 1050px) {
  .topbar { gap: 12px; }
  .brand-lockup { min-width: 170px; }
  .repository-indicator { flex: 1; max-width: none; }
  .toolbar { margin-left: 0; }
  .workspace { grid-template-columns: 190px minmax(0, 1fr); }
  .commit-sidebar { grid-column: 2; width: auto; border-top: 1px solid var(--border-subtle); border-left: 0; }
  .commit-sidebar .sidebar-heading h2 { max-width: 80%; }
  .commit-metadata { display: grid; grid-template-columns: 60px 1fr; gap: 7px 12px; }
  .commit-metadata dt { margin-top: 0; }
  .commit-metadata dd { margin: 0; }
}

@media (max-width: 720px) {
  .topbar { flex-wrap: wrap; gap: 12px; padding: 12px 14px; }
  .brand-lockup { min-width: 0; flex: 1; }
  .repository-indicator { order: 3; width: 100%; max-width: none; }
  .toolbar { gap: 5px; }
  .action-button { padding: 0 9px; }
  .theme-picker { min-width: 112px; }
  .workspace { display: block; }
  .branch-sidebar { border-right: 0; border-bottom: 1px solid var(--border-subtle); padding: 13px; }
  .branch-sidebar .sidebar-heading, .sidebar-footer { display: none; }
  .branch-group { display: inline-block; max-width: 50%; padding: 4px 6px; vertical-align: top; }
  .main-panel { padding: 12px; }
  .change-columns { grid-template-columns: 1fr; }
  .change-list { border-right: 0; border-bottom: 1px solid var(--border-subtle); }
  .diff-view { min-height: 170px; max-height: 360px; }
  .commit-row { grid-template-columns: 10px 62px minmax(0, 1fr); }
  .commit-author, .commit-date { display: none; }
  .welcome-card { margin: 5vh auto; padding: 30px 18px; }
  .commit-sidebar { width: auto; }
}
</style>
