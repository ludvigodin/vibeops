import { expect, test, type Page } from '@playwright/test';

async function installBridge(page: Page) {
  await page.addInitScript(() => {
    const data = {
      workspaces: [] as Record<string, unknown>[],
      projects: [] as Record<string, unknown>[],
      folders: [] as Record<string, unknown>[],
      plans: [] as Record<string, unknown>[],
      tasks: [] as Record<string, unknown>[],
      worktrees: [] as Record<string, unknown>[],
      profiles: [] as Record<string, unknown>[],
      runs: [] as Record<string, unknown>[],
      releases: [] as Record<string, unknown>[],
    };
    Object.assign(window, {
      isTauri: true,
      __TAURI_EVENT_PLUGIN_INTERNALS__: {
        unregisterListener: () => undefined,
      },
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        invoke: async (name: string, args: Record<string, unknown> = {}) => {
          switch (name) {
            case 'plugin:event|listen':
              return 1;
            case 'plugin:event|unlisten':
              return undefined;
            case 'snapshot':
              return structuredClone(data);
            case 'create_workspace': {
              const workspace = { id: String(data.workspaces.length + 1), name: args.name, kind: args.kind };
              data.workspaces.push(workspace);
              return workspace;
            }
            case 'rename_workspace': {
              const workspace = data.workspaces.find(item => item.id === args.workspaceId) as { id: string; name: string; kind: string } | undefined;
              if (!workspace) throw new Error('Workspace no longer exists.');
              workspace.name = String(args.name);
              workspace.kind = String(args.kind);
              return structuredClone(workspace);
            }
            case 'rename_project': {
              const project = data.projects.find(item => item.id === args.projectId && item.workspaceId === args.workspaceId) as
                { id: string; name: string; workspaceId: string } | undefined;
              if (!project) throw new Error('Project does not belong to this workspace.');
              project.name = String(args.name);
              return structuredClone(project);
            }
            case 'open_folder': {
              const path = String(args.path);
              const isGit = path === '/tmp/portal' || path.includes('portal') || path.includes('repo');
              const name = path.split('/').filter(Boolean).at(-1) || (isGit ? 'portal' : 'notes');
              const project = {
                id: data.projects.length ? `project-${data.projects.length + 1}` : 'project',
                name, workspaceId: args.workspaceId,
              };
              data.projects.push(project);
              const folder = {
                id: path === '/tmp/portal' ? 'repo' : path === '/tmp/notes' ? 'notes' : isGit ? `repo-${data.folders.length + 1}` : `notes-${data.folders.length + 1}`,
                name, workspaceId: args.workspaceId, projectId: project.id, path, isGit,
              };
              data.folders.push(folder);
              return folder;
            }
            case 'rescan_folders': {
              for (const folder of data.folders) {
                if (folder.workspaceId !== args.workspaceId) continue;
                const path = String(folder.path);
                folder.isGit = path === '/tmp/portal' || path.includes('portal') || path.includes('repo') || path === '/tmp/notes-git';
              }
              return structuredClone(data.folders.filter(item => item.workspaceId === args.workspaceId));
            }
            case 'git_status': {
              if (!String(args.folderId).startsWith('repo') && args.folderId !== 'repo') {
                throw new Error('Git queried the wrong folder');
              }
              return {
                branch: args.worktreeId ? '(detached)' : 'main', commit: 'a'.repeat(40),
                upstream: null, ahead: 0, behind: 0, changes: [], branches: ['main'], remotes: ['origin'],
              };
            }
            case 'create_worktree': {
              const tree = {
                id: data.worktrees.length ? `managed-checkout-${data.worktrees.length + 1}` : 'managed-checkout',
                folderId: args.folderId, path: '/tmp/worktrees/portal',
                commit: 'a'.repeat(40), createdAt: new Date().toISOString(),
              };
              data.worktrees.push(tree);
              return tree;
            }
            case 'git_diff': {
              if (!args.worktreeId) throw new Error('Diff queried the wrong checkout');
              return { text: '+managed checkout patch', truncated: false };
            }
            case 'save_plan': {
              data.plans.push({ ...(args.entry as Record<string, unknown>), id: 'plan', workspaceId: args.workspaceId });
              return 'plan';
            }
            case 'agent_capabilities':
              return [{
                id: 'cursor', name: 'Cursor', executable: '/usr/local/bin/agent', ready: true,
                acpAvailable: false, detail: 'CLI ready', transport: 'cli',
              }];
            case 'cursor_hook_setup':
              return {
                version: 1,
                hooks: {
                  sessionStart: [{ command: "python3 '/tmp/cursor-hook.py' '/tmp/inbox' sessionStart" }],
                  sessionEnd: [{ command: "python3 '/tmp/cursor-hook.py' '/tmp/inbox' sessionEnd" }],
                  beforeSubmitPrompt: [{ command: "python3 '/tmp/cursor-hook.py' '/tmp/inbox' beforeSubmitPrompt" }],
                  postToolUse: [{ command: "python3 '/tmp/cursor-hook.py' '/tmp/inbox' postToolUse" }],
                  stop: [{ command: "python3 '/tmp/cursor-hook.py' '/tmp/inbox' stop" }],
                },
              };
            case 'start_agent': {
              const input = args.input as Record<string, unknown>;
              const run = {
                id: `run-${data.runs.length + 1}`, workspaceId: args.workspaceId, folderId: input.folderId,
                taskId: null, worktreeId: null, kind: 'agent', provider: input.provider, title: input.title,
                cwd: '/tmp/portal', status: 'running', startedAt: new Date().toISOString(),
                finishedAt: null, exitCode: null, report: null,
              };
              data.runs.push(run);
              return run;
            }
            case 'run_events':
              return [];
            case 'cancel_run':
              return undefined;
            case 'save_profile': {
              const input = args.input as Record<string, unknown>;
              data.profiles = [{ id: 'profile', ...input }];
              return 'profile';
            }
            case 'create_release': {
              const release = {
                id: 'release', workspaceId: args.workspaceId, name: args.name, createdAt: new Date().toISOString(),
                pins: args.pins, requireTests: args.requireTests, stagingApprovedAt: null, stagingEvidence: null,
                productionApprovedAt: null,
              };
              data.releases.push(release);
              return release;
            }
            case 'release_readiness':
              return [];
            case 'approve_release': {
              const release = data.releases.find(item => item.id === args.releaseId);
              if (!release) throw new Error('Missing release');
              if (args.step === 'staging') release.stagingApprovedAt = new Date().toISOString();
              if (args.step === 'evidence') release.stagingEvidence = args.evidence;
              if (args.step === 'production') release.productionApprovedAt = new Date().toISOString();
              return undefined;
            }
            case 'ci_workflow_preview':
              return {
                endpoint: 'https://api.github.com/repos/acme/portal/actions/workflows/staging.yml/dispatches',
                body: {
                  ref: 'main',
                  inputs: {
                    vibeops_manifest: '{"id":"release"}',
                    vibeops_provider: 'github-actions',
                    vibeops_target: 'acme/portal',
                    vibeops_environment: 'staging',
                  },
                },
              };
            case 'ci_dispatches':
              return [];
            case 'dispatch_staging':
              return {
                id: 'dispatch', provider: 'github_actions', target: 'acme/portal', workflow: 'acme/portal/staging.yml',
                workflowRef: 'main', status: 'accepted', createdAt: new Date().toISOString(), detail: 'Queued',
                remoteRunId: null, remoteRun: null,
              };
            case 'update_secret':
              return undefined;
            default:
              throw new Error(`Unexpected desktop bridge call ${name}`);
          }
        },
      },
    });
  });
}

async function createWorkspace(page: Page, name: string) {
  await page.getByRole('button', { name: 'Create workspace' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Workspace name').fill(name);
  await dialog.getByRole('button', { name: 'Create workspace' }).click();
  await expect(page.getByRole('heading', { name })).toBeVisible();
}

test('workspace, project, checkout, and plan flows call the desktop bridge', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  const pageErrors: string[] = [];
  page.on('pageerror', error => pageErrors.push(error.message));
  await installBridge(page);
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Operations overview' })).toBeVisible();
  await createWorkspace(page, 'Studio North');
  await page.getByRole('main').getByRole('button', { name: 'Rename workspace' }).click();
  let dialog = page.getByRole('dialog');
  await expect(dialog).toHaveAccessibleName('Rename workspace');
  await dialog.getByLabel('Workspace name').fill('Studio South');
  await dialog.getByRole('button', { name: 'Save changes' }).click();
  await expect(page.getByRole('heading', { name: 'Studio South' })).toBeVisible();

  await page.getByRole('button', { name: 'Open projects' }).click();
  await page.getByRole('button', { name: 'Add folder' }).click();
  dialog = page.getByRole('dialog');
  await expect(dialog).toHaveAccessibleName('Add folder');
  await dialog.getByLabel('Folder path').fill('/tmp/notes');
  await dialog.getByRole('button', { name: 'Open folder' }).click();
  await expect(page.getByText('/tmp/notes')).toBeVisible();

  await page.getByRole('button', { name: 'Rename project' }).click();
  dialog = page.getByRole('dialog');
  await expect(dialog).toHaveAccessibleName('Rename project');
  await dialog.getByLabel('Project name').fill('Portal');
  await dialog.getByRole('button', { name: 'Save changes' }).click();
  await expect(page.getByText('Portal', { exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Add folder' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Folder path').fill('/tmp/portal');
  await dialog.getByRole('button', { name: 'Open folder' }).click();
  await page.getByRole('button', { name: /portal \/tmp\/portal Git repository/ }).click();
  await page.getByRole('button', { name: 'Create worktree' }).click();
  await expect(page.getByLabel('Checkout to inspect')).toHaveValue('managed-checkout');
  await expect(page.getByText('(detached)', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Show diff' }).click();
  await expect(page.getByText('+managed checkout patch')).toBeVisible();
  expect(await page.getByRole('main').evaluate(main => main.scrollWidth - main.clientWidth)).toBeLessThanOrEqual(1);
  await page.getByLabel('Checkout to inspect').selectOption({ label: 'Registered checkout' });
  await expect(page.locator('.git-summary').getByText('main', { exact: true })).toBeVisible();
  await expect(page.getByText('+managed checkout patch')).toHaveCount(0);

  await page.getByRole('button', { name: 'Plans', exact: true }).click();
  await page.getByRole('button', { name: 'New plan' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Title').fill('Ship the portal');
  await dialog.getByLabel('Description (Markdown)').fill('## Acceptance criteria\n\n- Ship the dashboard');
  await dialog.getByRole('button', { name: 'Preview Markdown' }).click();
  await expect(dialog.getByRole('heading', { name: 'Acceptance criteria' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('heading', { name: 'Ship the portal' })).toBeVisible();

  await page.getByRole('button', { name: 'New workspace' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Workspace name').fill('Personal');
  await dialog.getByRole('button', { name: 'Create workspace' }).click();
  await expect(page.getByRole('heading', { name: 'Personal' })).toBeVisible();
  await page.getByRole('button', { name: 'Plans', exact: true }).click();
  await expect(page.getByText('No plans yet')).toBeVisible();
  await page.getByLabel('Workspace', { exact: true }).selectOption({ label: 'All workspaces' });
  await expect(page.getByRole('heading', { name: 'Operations overview' })).toBeVisible();
  await expect(page.getByRole('button', { name: /Studio South/ })).toBeVisible();
  expect(pageErrors).toEqual([]);
});

test('agents, releases, and integrations call the desktop bridge', async ({ page }) => {
  const pageErrors: string[] = [];
  page.on('pageerror', error => pageErrors.push(error.message));
  await installBridge(page);
  await page.goto('/');
  await createWorkspace(page, 'Studio North');

  await page.getByRole('button', { name: 'Open projects' }).click();
  await page.getByRole('button', { name: 'Add folder' }).click();
  let dialog = page.getByRole('dialog');
  await dialog.getByLabel('Folder path').fill('/tmp/portal');
  await dialog.getByRole('button', { name: 'Open folder' }).click();

  await page.getByRole('button', { name: 'Agents', exact: true }).click();
  await expect(page.getByText('CLI ready', { exact: true }).first()).toBeVisible();
  await page.getByRole('button', { name: 'Generate hook configuration' }).click();
  await expect(page.getByText('sessionStart')).toBeVisible();
  await page.getByRole('button', { name: 'New session' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Session name').fill('Inspect checkout');
  await dialog.getByLabel('Prompt').fill('Summarize the repository');
  await dialog.getByRole('button', { name: 'Start session' }).click();
  await expect(page.getByRole('heading', { name: 'Inspect checkout' })).toBeVisible();
  await page.getByRole('main').getByRole('button', { name: 'Agents' }).click();

  await page.getByRole('button', { name: 'Releases', exact: true }).click();
  await page.getByRole('button', { name: 'New manifest' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Manifest name').fill('v1.0.0');
  await dialog.getByText('portal', { exact: true }).click();
  await dialog.getByRole('button', { name: 'Pin commits' }).click();
  await expect(page.getByRole('heading', { name: 'v1.0.0' })).toBeVisible();
  await page.getByRole('button', { name: 'Review staging approval' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Record approval' }).click();
  await page.getByLabel('Target identifier').fill('acme/portal');
  await page.getByLabel('GitHub workflow').fill('acme/portal/staging.yml');
  await page.getByRole('button', { name: 'Preview request' }).click();
  await expect(page.getByText('vibeops_environment')).toBeVisible();
  await page.getByRole('button', { name: 'Review staging dispatch' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Send staging request' }).click();
  await expect(page.getByText('acme/portal/staging.yml · main')).toBeVisible();

  await page.getByRole('button', { name: 'Integrations', exact: true }).click();
  await page.getByLabel('Credential').fill('ghp_exampletoken');
  await page.getByRole('button', { name: 'Save credential' }).click();
  await expect(page.getByText('Credential saved to macOS Keychain.')).toBeVisible();
  expect(pageErrors).toEqual([]);
});

test('the plain browser shows native launch guidance', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Open VibeOps on your desktop' })).toBeVisible();
});

test('workspace select recovers after canceling new workspace', async ({ page }) => {
  await installBridge(page);
  await page.goto('/');
  await createWorkspace(page, 'Studio North');
  await page.getByLabel('Workspace', { exact: true }).selectOption({ label: '+ New workspace' });
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByLabel('Workspace', { exact: true })).toHaveValue('1');
});
