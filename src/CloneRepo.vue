<script setup lang="ts">
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { nextTick, ref } from "vue";

const emit = defineEmits<{
  close: [];
  cloned: [repoPath: string];
}>();

const repoUrl = ref("");
const destination = ref("");
const message_error = ref("");
const show_message_error = ref(false);
const cloning = ref(false);

async function git_clone() {
  if (cloning.value) return;
  cloning.value = true;

  try {
    const clonedRepoPath = await invoke<string>("git_clone", {
      repoPath: destination.value,
      url: repoUrl.value,
    });
    show_message_error.value = false;
    await nextTick();
    emit("cloned", clonedRepoPath);
  }
  catch (error) {
    console.error("Błąd:", error);
    message_error.value = String(error);
    show_message_error.value = true;
  }
  finally {
    cloning.value = false;
  }
}

async function selectFolder() {
  try {
    const selected = await open({
      directory: true,
    });

    if (selected) {
      destination.value = selected;
    }
  }
  catch (error) {
    message_error.value = String(error);
    show_message_error.value = true;
  }
}
</script>

<template>
  <div class="dialog-heading">
    <span class="eyebrow">REMOTE REPOSITORY</span>
    <h2>Clone repository</h2>
    <p>Copy a remote repository to your local machine.</p>
  </div>

  <label class="field-label" for="repository-url">Repository URL</label>
  <input
    id="repository-url"
    v-model="repoUrl"
    placeholder="https://example.com/owner/repository.git"
    class="input"
  />

  <label class="field-label" for="repository-destination">Parent folder</label>
  <input
    id="repository-destination"
    v-model="destination"
    placeholder="Choose where to clone"
    class="input"
    readonly
    @click="selectFolder"
  />

  <div v-if="show_message_error" class="error-message" role="alert">
    {{ message_error }}
    <button aria-label="Dismiss error" title="Dismiss error" @click="show_message_error = false">×</button>
  </div>

  <div class="dialog-actions">
    <button class="btn" :disabled="cloning" @click="emit('close')">Cancel</button>
    <button class="btn btn-primary" :disabled="cloning || !repoUrl || !destination" @click="git_clone">
      {{ cloning ? 'Cloning…' : 'Clone repository' }}
    </button>
  </div>
</template>

<style scoped>
.dialog-heading h2 {
  margin: 7px 0 4px;
  color: var(--text-primary);
  font-size: 19px;
}

.dialog-heading p {
  margin: 0 0 22px;
  color: var(--text-muted);
  font-size: 12px;
}

.field-label {
  display: block;
  margin: 14px 0 6px;
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
}

.input {
  width: 100%;
  padding: 10px 11px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  color: var(--text-primary);
  background: var(--input-background);
  font-size: 12px;
}

.input::placeholder {
  color: var(--text-muted);
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 24px;
}

.btn {
  min-height: 36px;
  padding: 0 13px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  color: var(--text-secondary);
  background: var(--surface-raised);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.btn-primary {
  border-color: var(--accent-primary-border);
  color: var(--accent-primary);
  background: var(--accent-primary-soft);
}

.btn-primary:hover:not(:disabled) {
  border-color: var(--accent-primary-hover);
  color: var(--accent-on-primary);
  background: var(--accent-primary-hover);
}

.btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.error-message {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
  margin: 12px 0 0;
  color: var(--git-error);
  font-size: 12px;
  overflow-wrap: anywhere;
}

.error-message button {
  flex: none;
  border: 0;
  color: inherit;
  background: transparent;
  font-size: 18px;
  line-height: 1;
  cursor: pointer;
}
</style>
