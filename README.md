# VibeOps

![VibeOps operations overview](docs/overview.png)

A local-first macOS desktop command center for development across independent companies, clients, and personal projects. VibeOps uses Tauri v2, Rust, React, TypeScript, SQLite, and Git.

## Architecture

React talks to a Rust backend over Tauri IPC. Domain state lives in SQLite. Secrets stay in macOS Keychain. Git, agent CLIs, Playwright, and GitHub Actions run as local processes under your OS identity.

```mermaid
flowchart LR
  UI[React UI] -->|invoke / events| Core[Tauri Rust core]
  Core --> DB[(SQLite)]
  Core --> Keychain[macOS Keychain]
  Core --> FS[App Support worktrees<br/>hooks inbox / reports]
  Core --> Git[Git]
  Core --> Agents[Cursor / Codex / Claude<br/>CLI or ACP]
  Core --> Tests[Playwright]
  Core --> GH[GitHub Actions API]
```

Workspaces group projects and folders on disk. Plans, runs, and releases hang off that same scope.

```mermaid
erDiagram
  Workspace ||--o{ Project : contains
  Project ||--o{ Folder : registers
  Folder ||--o{ Worktree : manages
  Folder ||--o{ TestProfile : configures
  Workspace ||--o{ Plan : owns
  Plan ||--o{ Task : contains
  Workspace ||--o{ Run : records
  Folder ||--o{ Run : targets
  Task ||--o| Run : may_launch
  Worktree ||--o| Run : may_host
  Workspace ||--o{ Release : owns
  Release ||--o{ Pin : pins
  Folder ||--o{ Pin : referenced
  Release ||--o{ Dispatch : staging_ci
```

## Run locally

Install Xcode or its Command Line Tools, Git 2.38 or newer for merge previews, Node.js 24 LTS, and Rust stable. The locked toolchain was tested with Rust 1.100 and Apple Git 2.50.

```sh
npm ci
npm run tauri dev
```

Open **Overview → New workspace → Open projects → New project**. Register a repository root or any ordinary directory using its existing path. The workspace switcher includes an **All workspaces** dashboard. On macOS, the database and managed worktrees are stored under `~/Library/Application Support/app.vibeops.desktop/`.

To build a local application bundle and install it:

```sh
npm run bundle
```

Copy `src-tauri/target/release/bundle/macos/VibeOps.app` to `/Applications`, then open it from Spotlight. The installed app checks the public GitHub release on launch. When a newer signed version is available, the sidebar offers to download it and relaunch.

To publish an update, bump `version` in `src-tauri/tauri.conf.json`, commit that change, and push a matching tag such as `v0.1.1`. The release workflow builds the macOS app and uploads `latest.json` to GitHub Releases. Signing uses the private key at `~/.tauri/vibeops.key`. Keep that file on this Mac, and store the same key as the `TAURI_SIGNING_PRIVATE_KEY` Actions secret before the first tagged release.

The app bundle is written under `src-tauri/target/release/bundle/macos/`. Signing and notarization for copies you send to other Macs require an Apple developer identity. The desktop target and Keychain integration were developed for macOS.

## What you can do

| Module | Local workflow |
| --- | --- |
| Projects | Create projects within multiple workspaces and register existing Git repositories or ordinary folders. |
| Git | Inspect status, history, and diffs. Fetch remotes, switch or create branches on a clean checkout, fast-forward pull, and push after an explicit review confirmation. Simulate a merge and create or remove managed worktrees. |
| Plans | Write and preview Markdown plans and tasks, update their status, and attach tasks to agent launches. |
| Agents | Probe Cursor, Codex, and Claude Code capabilities. Launch read-only CLI or supported ACP sessions, watch activity and logs, and stop VibeOps-managed processes. Observe Cursor IDE sessions using opt-in hooks. |
| Testing | Configure a local Playwright profile with a config file, project, and title filter. Run it in the source folder or a managed worktree. Review duration, test outcomes, exit status, and logs. |
| Releases | Save immutable multi-repository commit manifests, optionally require a qualifying Playwright run on each pinned commit, record staging approval and verification, and record a separate production approval. |
| Remote CI | Preview requests for GitHub Actions, Vercel, or Supabase. Explicitly send staging workflow dispatches via GitHub Actions and refresh the workflow result when GitHub returns a run ID. Production is preview and approval only. |
| Integrations | Save or remove a workspace-, provider-, and environment-scoped credential in macOS Keychain. |

### Agent launch

Repository sessions get a detached checkout at the selected revision. Plain-folder sessions use the registered path. Provider transports stay read-only.

```mermaid
sequenceDiagram
  participant UI as React UI
  participant Core as start_agent
  participant Git as git
  participant Prov as providers / ACP
  participant PM as ProcessManager
  participant DB as SQLite

  UI->>Core: folder, provider, transport, prompt, revision, task?
  alt git folder
    Core->>Git: create managed worktree
    Git-->>Core: App Support checkout
  else plain folder
    Core->>Core: use registered path
  end
  alt CLI
    Core->>Prov: Cursor Ask / Codex read-only / Claude Read+Glob+Grep
  else ACP
    Core->>Prov: negotiate Ask mode and deny FS/terminal/perms
  end
  Core->>PM: spawn scrubbed environment
  PM->>DB: run + streamed events
  PM-->>UI: run-change
```

### Release to staging CI

Local evidence and staging approval come first. Dispatch always goes through GitHub Actions `workflow_dispatch`, including Vercel and Supabase targets.

```mermaid
flowchart TD
  Create[Create release pins] --> Gate{Require tests?}
  Gate -->|yes| Evidence[Qualifying Playwright runs<br/>at exact commits]
  Gate -->|no| Staging
  Evidence --> Staging[Approve staging]
  Staging --> Preview[Preview workflow and inputs]
  Preview --> Confirm[Confirm workflow, ref, and target]
  Confirm --> Dispatch[Dispatch staging via GitHub Actions]
  Dispatch --> Keychain[Read GitHub Actions staging token]
  Dispatch --> Refresh[Refresh run status when an ID returns]
  Refresh --> Manual[Verify in GitHub before production]
```

### Git and process boundaries

Merging commits, resetting, and deleting branches stay outside VibeOps. Merge previews compare two resolved commit IDs and may write temporary tree objects to Git’s local object database. Your branch, index, and checked-out files stay in place. Fetch updates remote-tracking branches with configured Git authentication. Branch switch and fast-forward pull require a clean checkout. Push requires a reviewed destination and commit plus an explicit confirmation. Merge previews and manifests require reachable local commits.

Agent launches from repositories use a distinct detached checkout at the selected revision. They start with committed content, so they omit dirty changes and untracked files from the original checkout. Plain-folder sessions use the registered directory. Remove an unused checkout from **Projects** after review. Linked worktrees share objects and repo configuration. Inspect a managed checkout from **Projects** or follow **Inspect worktree** in a run.

Provider read-only modes and a restricted environment are used for agent sessions. Workspace isolation is logical. Locally installed providers, Git-configured tools, and Playwright projects run with your OS identity and may read local files or use their own authenticated configuration. Register trusted repositories and dependencies. Keep production credentials and private data outside agent-accessible folders and provider configuration. VibeOps Keychain credentials are never added to agent or Playwright environments. Agent messages and process output are stored locally, with the most recent 500 events per run displayed. Treat the database as sensitive project data.

### Agents

Install and sign in to your provider in its own CLI, then select **Agents → Scan CLIs**. Capability checks inspect local help output where available. Provider sign-in, model availability, and network access are checked by the provider when a run starts.

- **Cursor** uses the standalone `cursor-agent` or `agent` CLI with Ask mode, sandboxing enabled, and newline-delimited JSON output. Install the standalone CLI separately from Cursor Desktop.
- **Codex** uses `codex exec` with its read-only sandbox and shell approvals disabled. VibeOps can also find the CLI bundled with the ChatGPT desktop app in `/Applications`.
- **Claude Code** uses print mode with the read-only Read, Glob, and Grep tools. MCP tools are disabled.
- **ACP** is available for Cursor when its CLI exposes `acp`, or for locally installed `codex-acp` and `claude-agent-acp` executables. VibeOps negotiates ACP v1, requires an Ask/read-only mode, and denies client filesystem, terminal, and permission requests before sending a prompt. Select the CLI transport if a provider cannot negotiate a supported mode.
- **Cursor IDE hooks** are available under **Agents → Cursor IDE hooks**. Add the generated entries to the selected folder’s `.cursor/hooks.json`. Replace earlier VibeOps entries and keep any unrelated hooks. The forwarding script requires Python 3 and reports local turn starts, completion, and tool-call activity without recording prompts or tool arguments. Cursor IDE sessions remain controlled in Cursor.

```mermaid
flowchart LR
  CursorIDE[Cursor IDE] --> HooksJSON[.cursor/hooks.json]
  HooksJSON --> Script[cursor-hook.py]
  Script --> Inbox[App Support/cursor-hooks]
  Inbox --> Watcher[hooks watcher]
  Watcher --> DB[(runs / run_events)]
  Watcher --> UI[run-change]
```

[Cursor CLI](https://cursor.com/docs/cli/overview) · [Cursor hooks](https://cursor.com/docs/hooks) · [Claude Code CLI](https://code.claude.com/docs/en/cli-reference) · [ACP v1](https://agentclientprotocol.com/protocol/v1/initialization)

### Testing and release evidence

Install Playwright Test and its browser in the target project. VibeOps uses a project-local CLI under `node_modules` and never runs a package download for you. Install dependencies in each worktree where you want to run tests. You can instantiate a separate worktree from a pinned commit in **Projects → Worktrees**. The optional release gate accepts a successful run with at least one passing test, no failures or flaky tests, and the same clean Git commit before and after the run. The gate is local evidence and is independent of CI execution.

[Playwright Test setup](https://playwright.dev/docs/intro) · [Playwright reporters](https://playwright.dev/docs/test-reporters)

### Configure staging CI

In **Integrations**, save a GitHub token with **Actions: write** for the selected repository under **GitHub Actions → Staging**. Use a staging-only workflow under your control with `workflow_dispatch` and these four string inputs.

| Input | Value |
| --- | --- |
| `vibeops_manifest` | JSON with the manifest ID, name, and a list of folder identifiers, labels, and full commit hashes. |
| `vibeops_provider` | `github-actions`, `vercel`, or `supabase`. |
| `vibeops_target` | The destination identifier entered and reviewed in VibeOps. |
| `vibeops_environment` | Always `staging` for actual dispatch. |

In GitHub, bind the job to a protected staging environment, map manifest folder labels/IDs to approved repositories, verify each pin, and check out the **manifest SHA**. Pass workflow inputs through environment variables when invoking a shell. The workflow branch or tag selects the workflow definition. Use GitHub environment secrets for any Vercel or Supabase actions in the workflow. VibeOps has a single GitHub dispatch transport for all three provider targets. Keychain slots can retain provider credentials, while the dispatch path uses only the GitHub staging credential.

**Releases → Remote CI** shows the exact staging request before dispatch. VibeOps requires staging approval and a second confirmation of the remote workflow, ref, and target. Use **Refresh workflow status** to check a returned run ID in VibeOps. Check GitHub directly when the API accepts a dispatch without returning an ID. On an ambiguous response, VibeOps records the uncertainty and blocks duplicate dispatch for that exact request. Inspect the run in GitHub and record staging verification manually before approving production.

[GitHub workflow dispatch API](https://docs.github.com/en/rest/actions/workflows#create-a-workflow-dispatch-event) · [GitHub workflow run API](https://docs.github.com/en/rest/actions/workflow-runs#get-a-workflow-run)

## Checks

```sh
npm run lint
npm run knip
npm run build
npx playwright install chromium
npm run test:ui
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

The browser tests use the desktop IPC contract with an in-memory test bridge. The Rust suite exercises the real SQLite, Git, process, and local integration implementations. To additionally exercise an actual Playwright project through Rust, set `VIBEOPS_PLAYWRIGHT_FIXTURE` to an absolute path for a disposable project with local Playwright dependencies and a passing test titled **VibeOps smoke**. The fixture test is otherwise skipped. No provider sign-in or remote workflow is needed for routine tests.
