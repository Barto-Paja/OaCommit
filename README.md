# OaCommit

OaCommit is a desktop Git client built with Tauri 2, Vue 3, TypeScript, Rust, and `git2`. It focuses on opening a local repository, reviewing its history and working tree, staging changes, and creating commits.

## Current status

This project is under active development and is **not ready for a public release**. Whole-file and partial text stage/unstage/discard, plus commits from the index, are implemented. Partial actions are unavailable for binary, added, deleted, renamed, copied, and type-changed files. See [the release readiness assessment](docs/release-readiness.md) for verified builds and remaining release blockers.

The repository currently has no `LICENSE`. Do not assume that the source is available under an open source license until one is selected and added.

## Development setup

Install Node.js with npm, Rust with Cargo, and the native dependencies required by Tauri for your operating system. Then, from the repository root:

```sh
npm install
npm run tauri dev
```

To build the frontend:

```sh
npm run build
```

To build the desktop application and platform bundles:

```sh
npm run tauri build
```

The available bundle formats depend on the host platform and its Tauri build dependencies. At the time of this assessment, Linux `.deb` and `.rpm` bundles were generated; AppImage bundling failed, and Windows/macOS builds have not been verified.

## Basic use

1. Open OaCommit and choose a local Git repository.
2. Review the **Staged** and **Unstaged** file lists and select a file to inspect its diff.
3. Use **Stage** or **Unstage** for a whole file. For supported text files, select added or removed lines with the checkboxes, then stage, unstage, or discard that selection; hunk controls are available as well.
4. Enter a commit message and commit the staged changes. Only the index is committed; remaining working tree edits stay unstaged.
5. Use **Git settings** in the top bar to configure your commit name and email. Choose global settings for all repositories or local settings for the open repository. The advanced view edits other Git configuration keys.

Discard is destructive. The app asks for confirmation and checks that the displayed change has not gone stale before applying the operation.

## Known limitations

- Partial hunk and line operations do not support binary, added, deleted, renamed, copied, or type-changed files.
- Conflict resolution, remote synchronization, and support for Windows/macOS have not been verified as release features.
- A Git author name and email must be configured in **Git settings** before creating commits.

## Checks

Run the Rust tests with `cargo test` from `src-tauri/`. Run `npm run build` from the repository root to type-check and build the frontend. The release readiness report records the latest outcomes.
