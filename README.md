# OaCommit

OaCommit is a desktop Git client built with Tauri 2, Vue 3, TypeScript, Rust, and `git2`. It focuses on opening a local repository, reviewing its history and working tree, staging changes, and creating commits.

## Current status

This project is under active development and is **not ready for a public release**. Whole-file stage/unstage, text-hunk stage/unstage/discard, and commits from the index are implemented. Selecting individual lines is not implemented yet. Partial hunk actions are unavailable for binary, added, deleted, and renamed files. See [the release readiness assessment](docs/release-readiness.md) for verified builds and remaining release blockers.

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
3. Use **Stage** or **Unstage** for a whole file. For supported text files, use the hunk controls to move or discard one hunk.
4. Enter a commit message and commit the staged changes. Only the index is committed; remaining working tree edits stay unstaged.

Discard is destructive. The app asks for confirmation and checks that the displayed change has not gone stale before applying the operation.

## Known limitations

- Individual-line stage, unstage, and discard are not available.
- Partial hunk operations do not support binary, added, deleted, or renamed files.
- Conflict resolution, remote synchronization, and support for Windows/macOS have not been verified as release features.
- A Git author name and email must be configured for commits.

## Checks

Run the Rust tests with `cargo test` from `src-tauri/`. Run `npm run build` from the repository root to type-check and build the frontend. The release readiness report records the latest outcomes.
