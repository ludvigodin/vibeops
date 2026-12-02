import { expect, test } from '@playwright/test';

test('workspace, project, checkout, and plan flows call the desktop bridge', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  const pageErrors: string[] = [];
  page.on('pageerror', error => pageErrors.push(error.message));
  await page.addInitScript(() => {
    const data = {
      workspaces: [] as Record<string, unknown>[], projects: [] as Record<string, unknown>[],
      folders: [] as Record<string, unknown>[], plans: [] as Record<string, unknown>[],
      tasks: [], worktrees: [] as Record<string, unknown>[], profiles: [], runs: [], releases: [],
    };
    Object.assign(window, {
      isTauri: true,
      __TAURI_INTERNALS__: {
        transformCallback: () => 1,
        invoke: async (name: string, args: Record<string, unknown>) => {
          switch (name) {
            case 'plugin:event|listen': return 1;
            case 'snapshot': return structuredClone(data);
            case 'create_workspace': {
              const workspace = { id: String(data.workspaces.length + 1), name: args.name, kind: args.kind };
              data.workspaces.push(workspace);
              return workspace;
            }
            case 'create_project': {
              const project = { id: 'project', name: args.name, workspaceId: args.workspaceId };
              data.projects.push(project);
              return project;
            }
            case 'register_folder': {
              const isGit = args.path === '/tmp/portal';
              const folder = { id: isGit ? 'repo' : 'notes', name: args.name || (isGit ? 'portal' : 'notes'),
                workspaceId: args.workspaceId, projectId: args.projectId, path: args.path, isGit };
              data.folders.push(folder);
              return folder;
            }
            case 'git_status': {
              if (args.folderId !== 'repo') throw new Error('Git queried the wrong folder');
              return { branch: args.worktreeId ? '(detached)' : 'main', commit: 'a'.repeat(40),
                upstream: null, ahead: 0, behind: 0, changes: [], branches: ['main'], remotes: [] };
            }
            case 'create_worktree': {
              const tree = { id: 'managed-checkout', folderId: 'repo', path: '/tmp/worktrees/portal',
                commit: 'a'.repeat(40), createdAt: new Date().toISOString() };
              data.worktrees.push(tree);
              return tree;
            }
            case 'git_diff': {
              if (args.worktreeId !== 'managed-checkout') throw new Error('Diff queried the wrong checkout');
              return { text: '+managed checkout patch', truncated: false };
            }
            case 'save_plan': {
              data.plans.push({ ...args.entry as Record<string, unknown>, id: 'plan', workspaceId: args.workspaceId });
              return 'plan';
            }
            default: throw new Error(`Unexpected desktop bridge call ${name}`);
          }
        },
      },
    });
  });
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Operations overview' })).toBeVisible();
  await page.getByRole('button', { name: 'Create workspace' }).click();
  let dialog = page.getByRole('dialog');
  await expect(dialog.getByLabel('Workspace name')).toBeFocused();
  await dialog.getByLabel('Workspace name').fill('Studio North');
  await dialog.getByLabel('Workspace type').selectOption('Company');
  await dialog.getByRole('button', { name: 'Create workspace' }).click();
  await expect(page.getByRole('heading', { name: 'Studio North' })).toBeVisible();

  await page.getByRole('button', { name: 'Open projects' }).click();
  await page.getByRole('button', { name: 'New project' }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Project name').fill('Customer portal');
  await dialog.getByRole('button', { name: 'Create project' }).click();
  await expect(dialog).toHaveAccessibleName('Add folder to Customer portal');
  await dialog.getByLabel('Folder path').fill('/tmp/notes');
  await dialog.getByRole('button', { name: 'Register folder' }).click();
  await expect(page.getByText('/tmp/notes')).toBeVisible();

  await page.getByRole('button', { name: 'Add folder', exact: true }).click();
  dialog = page.getByRole('dialog');
  await dialog.getByLabel('Folder path').fill('/tmp/portal');
  await dialog.getByRole('button', { name: 'Register folder' }).click();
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
  await expect(page.getByRole('button', { name: /Studio North/ })).toBeVisible();
  expect(pageErrors).toEqual([]);
});

test('the plain browser shows native launch guidance', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Open VibeOps on your desktop' })).toBeVisible();
});
