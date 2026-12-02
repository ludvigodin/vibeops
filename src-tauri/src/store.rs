use crate::{hooks::HookEvent, model::*};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub workspaces: Vec<Workspace>,
    pub projects: Vec<Project>,
    pub folders: Vec<Folder>,
    pub plans: Vec<Plan>,
    pub tasks: Vec<Task>,
    pub worktrees: Vec<Worktree>,
    pub profiles: Vec<TestProfile>,
    pub runs: Vec<Run>,
    pub releases: Vec<Release>,
}

const SCHEMA: &str = "
CREATE TABLE workspaces (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL
);
CREATE TABLE projects (
    id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    name TEXT NOT NULL, UNIQUE(workspace_id, name), UNIQUE(id, workspace_id)
);
CREATE TABLE folders (
    id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, project_id TEXT NOT NULL,
    name TEXT NOT NULL, path TEXT NOT NULL, is_git INTEGER NOT NULL,
    FOREIGN KEY(project_id, workspace_id) REFERENCES projects(id, workspace_id),
    UNIQUE(project_id, path), UNIQUE(id, workspace_id)
);
CREATE TABLE plans (
    id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    title TEXT NOT NULL, markdown TEXT NOT NULL, status TEXT NOT NULL
);
CREATE TABLE tasks (
    id TEXT PRIMARY KEY, plan_id TEXT NOT NULL REFERENCES plans(id),
    title TEXT NOT NULL, markdown TEXT NOT NULL, status TEXT NOT NULL
);
CREATE TABLE worktrees (
    id TEXT PRIMARY KEY, folder_id TEXT NOT NULL REFERENCES folders(id),
    path TEXT NOT NULL UNIQUE, commit_hash TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE TABLE test_profiles (
    id TEXT PRIMARY KEY, folder_id TEXT NOT NULL REFERENCES folders(id),
    name TEXT NOT NULL, config TEXT NOT NULL, project TEXT NOT NULL, grep TEXT NOT NULL
);
CREATE TABLE runs (
    id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, folder_id TEXT NOT NULL,
    task_id TEXT REFERENCES tasks(id), worktree_id TEXT REFERENCES worktrees(id),
    kind TEXT NOT NULL, provider TEXT NOT NULL, title TEXT NOT NULL, cwd TEXT NOT NULL,
    status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT, exit_code INTEGER, report TEXT,
    FOREIGN KEY(folder_id, workspace_id) REFERENCES folders(id, workspace_id)
);
CREATE INDEX runs_workspace_time ON runs(workspace_id, started_at);
CREATE TABLE run_events (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, run_id TEXT NOT NULL REFERENCES runs(id),
    stream TEXT NOT NULL, kind TEXT NOT NULL, message TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE INDEX events_run_sequence ON run_events(run_id, sequence);
CREATE TABLE releases (
    id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    name TEXT NOT NULL, created_at TEXT NOT NULL,
    staging_approved_at TEXT, staging_evidence TEXT, production_approved_at TEXT,
    UNIQUE(workspace_id, name), UNIQUE(id, workspace_id)
);
CREATE TABLE release_pins (
    release_id TEXT NOT NULL, workspace_id TEXT NOT NULL, folder_id TEXT NOT NULL,
    commit_hash TEXT NOT NULL, PRIMARY KEY(release_id, folder_id),
    FOREIGN KEY(release_id, workspace_id) REFERENCES releases(id, workspace_id),
    FOREIGN KEY(folder_id, workspace_id) REFERENCES folders(id, workspace_id)
);
PRAGMA user_version=1;
";

const HOOK_SCHEMA: &str = "
CREATE TABLE hook_folders (
    folder_id TEXT PRIMARY KEY REFERENCES folders(id)
);
CREATE TABLE hook_sessions (
    folder_id TEXT NOT NULL REFERENCES folders(id), session TEXT NOT NULL,
    run_id TEXT NOT NULL REFERENCES runs(id), PRIMARY KEY(folder_id,session)
);
ALTER TABLE run_events ADD COLUMN source_id TEXT;
CREATE UNIQUE INDEX events_hook_receipt ON run_events(run_id, source_id) WHERE source_id IS NOT NULL;
PRAGMA user_version=2;
";

const CI_SCHEMA: &str = "
CREATE TABLE ci_dispatches (
    id TEXT PRIMARY KEY, release_id TEXT NOT NULL REFERENCES releases(id),
    provider TEXT NOT NULL, target TEXT NOT NULL, workflow TEXT NOT NULL, workflow_ref TEXT NOT NULL,
    status TEXT NOT NULL, created_at TEXT NOT NULL, detail TEXT
);
CREATE UNIQUE INDEX ci_dispatch_once ON ci_dispatches(release_id,provider,target,workflow,workflow_ref)
WHERE status IN ('submitting','accepted','unknown');
PRAGMA user_version=3;
";

const RELEASE_GATE_SCHEMA: &str = "
ALTER TABLE releases ADD COLUMN require_tests INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version=4;
";

const CI_STATUS_SCHEMA: &str = "
ALTER TABLE ci_dispatches ADD COLUMN remote_run_id INTEGER;
ALTER TABLE ci_dispatches ADD COLUMN remote_status TEXT;
ALTER TABLE ci_dispatches ADD COLUMN remote_conclusion TEXT;
ALTER TABLE ci_dispatches ADD COLUMN remote_updated_at TEXT;
UPDATE ci_dispatches SET remote_run_id=CAST(substr(detail,length('GitHub accepted the request. Workflow run ')+1) AS INTEGER)
    WHERE status='accepted' AND detail GLOB 'GitHub accepted the request. Workflow run [0-9]*.';
PRAGMA user_version=5;
";

const TASK_SCHEMA: &str = "
ALTER TABLE tasks ADD COLUMN acceptance TEXT NOT NULL DEFAULT '';
ALTER TABLE tasks ADD COLUMN assigned_provider TEXT;
ALTER TABLE tasks ADD COLUMN assigned_folder_id TEXT REFERENCES folders(id);
CREATE TABLE task_dependencies (
    task_id TEXT NOT NULL REFERENCES tasks(id),
    dependency_id TEXT NOT NULL REFERENCES tasks(id),
    PRIMARY KEY(task_id, dependency_id),
    CHECK (task_id <> dependency_id)
);
PRAGMA user_version=6;
";

const CANDIDATE_SCHEMA: &str = "
ALTER TABLE release_pins ADD COLUMN version TEXT NOT NULL DEFAULT '';
ALTER TABLE release_pins ADD COLUMN migration_version TEXT NOT NULL DEFAULT '';
ALTER TABLE release_pins ADD COLUMN test_profile TEXT;
ALTER TABLE ci_dispatches ADD COLUMN promote INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ci_dispatches ADD COLUMN staging_result TEXT;
ALTER TABLE ci_dispatches ADD COLUMN production_result TEXT;
CREATE UNIQUE INDEX ci_single_promotion ON ci_dispatches(release_id)
    WHERE promote=1 AND status IN ('submitting','accepted','unknown');
CREATE TABLE release_events (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    release_id TEXT NOT NULL REFERENCES releases(id),
    kind TEXT NOT NULL,
    detail TEXT NOT NULL,
    created_at TEXT NOT NULL
);
PRAGMA user_version=7;
";

const DISPATCH_FIELDS: &str = "ci_dispatches.id,provider,target,workflow,workflow_ref,
    ci_dispatches.status,ci_dispatches.created_at,detail,remote_run_id,remote_status,remote_conclusion,
    remote_updated_at,promote,staging_result,production_result";

fn json_column<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?.map(|value| {
        serde_json::from_str(&value).map_err(|cause| {
            rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(cause))
        })
    }).transpose()
}

fn dispatch(row: &Row<'_>) -> rusqlite::Result<Dispatch> {
    let remote_run_id: Option<i64> = row.get(8)?;
    let remote_status: Option<String> = row.get(9)?;
    let remote_run = if let (Some(id), Some(status)) = (remote_run_id, remote_status) {
        Some(WorkflowRun {
            id,
            status,
            conclusion: row.get(10)?,
            updated_at: row.get(11)?,
        })
    } else {
        None
    };
    Ok(Dispatch {
        id: row.get(0)?,
        provider: row.get(1)?,
        target: row.get(2)?,
        workflow: row.get(3)?,
        workflow_ref: row.get(4)?,
        status: row.get(5)?,
        created_at: row.get(6)?,
        detail: row.get(7)?,
        remote_run_id,
        remote_run,
        promote: row.get(12)?,
        staging: json_column(row, 13)?,
        production: json_column(row, 14)?,
    })
}

const RUN_FIELDS: &str = "id, workspace_id, folder_id, task_id, worktree_id,
                         kind, provider, title, cwd, status, started_at, finished_at, exit_code, report";

fn rows<T>(
    db: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
    map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut statement = db.prepare(sql).map_err(error)?;
    let records = statement.query_map(args, map).map_err(error)?;
    records.collect::<rusqlite::Result<Vec<_>>>().map_err(error)
}

fn workspace(row: &Row<'_>) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
    })
}

fn task(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        plan_id: row.get(1)?,
        title: row.get(2)?,
        markdown: row.get(3)?,
        status: row.get(4)?,
        details: TaskDetails {
            acceptance: row.get(5)?,
            assigned_provider: row.get(6)?,
            assigned_folder_id: row.get(7)?,
            dependencies: Vec::new(),
        },
    })
}

fn task_dependencies(db: &Connection, item: &mut Task) -> Result<()> {
    item.details.dependencies = rows(db,
        "SELECT dependency_id FROM task_dependencies WHERE task_id=? ORDER BY dependency_id",
        [&item.id], |row| row.get(0))?;
    Ok(())
}

fn folder(row: &Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        project_id: row.get(2)?,
        name: row.get(3)?,
        path: row.get(4)?,
        is_git: row.get(5)?,
    })
}

fn profile(row: &Row<'_>) -> rusqlite::Result<TestProfile> {
    Ok(TestProfile {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        name: row.get(2)?,
        config: row.get(3)?,
        project: row.get(4)?,
        grep: row.get(5)?,
    })
}

fn run(row: &Row<'_>) -> rusqlite::Result<Run> {
    let report: Option<String> = row.get(13)?;
    Ok(Run {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        folder_id: row.get(2)?,
        task_id: row.get(3)?,
        worktree_id: row.get(4)?,
        kind: row.get(5)?,
        provider: row.get(6)?,
        title: row.get(7)?,
        cwd: row.get(8)?,
        status: row.get(9)?,
        started_at: row.get(10)?,
        finished_at: row.get(11)?,
        exit_code: row.get(12)?,
        report: report
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .map_err(|cause| {
                rusqlite::Error::FromSqlConversionFailure(
                    13,
                    rusqlite::types::Type::Text,
                    Box::new(cause),
                )
            })?,
    })
}

fn release(row: &Row<'_>) -> rusqlite::Result<Release> {
    Ok(Release {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        name: row.get(2)?,
        created_at: row.get(3)?,
        staging_approved_at: row.get(4)?,
        staging_evidence: row.get(5)?,
        production_approved_at: row.get(6)?,
        pins: Vec::new(),
        require_tests: row.get(7)?,
    })
}

fn pins(db: &Connection, release_id: &str) -> Result<Vec<Pin>> {
    rows(
        db,
        "SELECT folder_id,commit_hash,version,migration_version,test_profile
         FROM release_pins WHERE release_id=? ORDER BY folder_id",
        [release_id],
        |row| {
            Ok(Pin {
                folder_id: row.get(0)?,
                commit: row.get(1)?,
                version: row.get(2)?,
                migration_version: row.get(3)?,
                test_profile: json_column(row, 4)?,
            })
        },
    )
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open(path).map_err(error)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(error)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")
            .map_err(error)?;
        let version: u32 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(error)?;
        let migrations = [
            SCHEMA,
            HOOK_SCHEMA,
            CI_SCHEMA,
            RELEASE_GATE_SCHEMA,
            CI_STATUS_SCHEMA,
            TASK_SCHEMA,
            CANDIDATE_SCHEMA,
        ];
        if version as usize > migrations.len() {
            return Err(format!("Unsupported VibeOps database version {version}."));
        }
        let pending = &migrations[version as usize..];
        if !pending.is_empty() {
            let tx = db.transaction().map_err(error)?;
            for migration in pending {
                tx.execute_batch(migration).map_err(error)?;
            }
            tx.commit().map_err(error)?;
        }
        db.execute(
            "UPDATE runs SET status='interrupted', finished_at=? WHERE status='running' AND provider<>'cursor_ide'",
            [now()],
        )
        .map_err(error)?;
        db.execute("UPDATE ci_dispatches SET status='unknown', detail='VibeOps quit before confirming the remote result. Check GitHub Actions.' WHERE status='submitting'", []).map_err(error)?;
        Ok(Self(Arc::new(Mutex::new(db))))
    }

    fn with<T>(&self, action: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        action(&mut *self.0.lock().map_err(error)?)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.with(|db| {
            let mut releases = rows(db, "SELECT id,workspace_id,name,created_at,staging_approved_at,
                staging_evidence,production_approved_at,require_tests FROM releases ORDER BY created_at DESC", [], release)?;
            for item in &mut releases {
                item.pins = pins(db, &item.id)?;
            }
            let mut tasks = rows(db, "SELECT id,plan_id,title,markdown,status,acceptance,
                assigned_provider,assigned_folder_id FROM tasks ORDER BY rowid", [], task)?;
            for item in &mut tasks {
                task_dependencies(db, item)?;
            }
            Ok(Snapshot {
                workspaces: rows(db, "SELECT id,name,kind FROM workspaces ORDER BY lower(name),id", [], workspace)?,
                projects: rows(db, "SELECT id,workspace_id,name FROM projects ORDER BY lower(name),id", [], |row| {
                    Ok(Project { id: row.get(0)?, workspace_id: row.get(1)?, name: row.get(2)? })
                })?,
                folders: rows(db, "SELECT id,workspace_id,project_id,name,path,is_git FROM folders ORDER BY lower(name),id", [], folder)?,
                plans: rows(db, "SELECT id,workspace_id,title,markdown,status FROM plans ORDER BY rowid DESC", [], |row| {
                    Ok(Plan { id: row.get(0)?, workspace_id: row.get(1)?, title: row.get(2)?,
                              markdown: row.get(3)?, status: row.get(4)? })
                })?,
                tasks,
                worktrees: rows(db, "SELECT id,folder_id,path,commit_hash,created_at FROM worktrees ORDER BY created_at DESC", [], |row| {
                    Ok(Worktree { id: row.get(0)?, folder_id: row.get(1)?, path: row.get(2)?,
                                  commit: row.get(3)?, created_at: row.get(4)? })
                })?,
                profiles: rows(db, "SELECT id,folder_id,name,config,project,grep FROM test_profiles ORDER BY lower(name),id", [], profile)?,
                runs: rows(db, &format!("SELECT {RUN_FIELDS} FROM (
                    SELECT {RUN_FIELDS}, ROW_NUMBER() OVER (PARTITION BY workspace_id ORDER BY started_at DESC, id) AS position
                    FROM runs) WHERE position <= 100 OR status='running' ORDER BY started_at DESC,id"), [], run)?,
                releases,
            })
        })
    }

    pub fn workspace(&self, workspace_id: &str) -> Result<Workspace> {
        self.with(|db| {
            db.query_row(
                "SELECT id,name,kind FROM workspaces WHERE id=?",
                [workspace_id],
                workspace,
            )
            .optional()
            .map_err(error)?
            .ok_or_else(|| "Workspace no longer exists.".into())
        })
    }

    pub fn create_workspace(&self, name: String, kind: String) -> Result<Workspace> {
        let item = Workspace {
            id: id(),
            name: required(&name, "Workspace name", 100)?,
            kind: workspace_kind(&kind)?,
        };
        self.with(|db| {
            db.execute(
                "INSERT INTO workspaces VALUES (?,?,?)",
                params![item.id, item.name, item.kind],
            )
            .map_err(error)?;
            Ok(item)
        })
    }

    pub fn rename_workspace(
        &self,
        workspace_id: String,
        name: String,
        kind: String,
    ) -> Result<Workspace> {
        let item = Workspace {
            id: workspace_id,
            name: required(&name, "Workspace name", 100)?,
            kind: workspace_kind(&kind)?,
        };
        self.with(|db| {
            let changed = db
                .execute(
                    "UPDATE workspaces SET name=?,kind=? WHERE id=?",
                    params![item.name, item.kind, item.id],
                )
                .map_err(error)?;
            if changed == 0 {
                return Err("Workspace no longer exists.".into());
            }
            Ok(item)
        })
    }

    pub fn create_project(&self, workspace_id: String, name: String) -> Result<Project> {
        self.workspace(&workspace_id)?;
        let item = Project {
            id: id(),
            workspace_id,
            name: required(&name, "Project name", 100)?,
        };
        self.with(|db| {
            let changed = db
                .execute(
                    "INSERT INTO projects VALUES (?,?,?) ON CONFLICT(workspace_id,name) DO NOTHING",
                    params![item.id, item.workspace_id, item.name],
                )
                .map_err(error)?;
            if changed == 0 {
                return Err("A project with that name already exists in this workspace.".into());
            }
            Ok(item)
        })
    }

    pub fn create_project_named(&self, workspace_id: &str, preferred: &str) -> Result<Project> {
        self.workspace(workspace_id)?;
        let preferred = required(preferred, "Project name", 100)?;
        self.with(|db| {
            for index in 0..1_000 {
                let name = if index == 0 {
                    preferred.clone()
                } else {
                    let suffix = format!(" ({})", index + 1);
                    if preferred.len() + suffix.len() <= 100 {
                        format!("{preferred}{suffix}")
                    } else {
                        let keep = 100usize.saturating_sub(suffix.len()).max(1);
                        let mut end = keep.min(preferred.len());
                        while end > 0 && !preferred.is_char_boundary(end) {
                            end -= 1;
                        }
                        format!("{}{suffix}", &preferred[..end.max(1.min(preferred.len()))])
                    }
                };
                let item = Project {
                    id: id(),
                    workspace_id: workspace_id.into(),
                    name,
                };
                let changed = db
                    .execute(
                        "INSERT INTO projects VALUES (?,?,?) ON CONFLICT(workspace_id,name) DO NOTHING",
                        params![item.id, item.workspace_id, item.name],
                    )
                    .map_err(error)?;
                if changed == 1 {
                    return Ok(item);
                }
            }
            Err("Could not allocate a unique project name in this workspace.".into())
        })
    }

    pub fn rename_project(
        &self,
        workspace_id: String,
        project_id: String,
        name: String,
    ) -> Result<Project> {
        self.workspace(&workspace_id)?;
        let item = Project {
            id: project_id,
            workspace_id,
            name: required(&name, "Project name", 100)?,
        };
        self.with(|db| {
            let conflict = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE workspace_id=? AND name=? AND id!=?)",
                    params![item.workspace_id, item.name, item.id],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(error)?;
            if conflict {
                return Err("A project with that name already exists in this workspace.".into());
            }
            let changed = db
                .execute(
                    "UPDATE projects SET name=? WHERE id=? AND workspace_id=?",
                    params![item.name, item.id, item.workspace_id],
                )
                .map_err(error)?;
            if changed == 0 {
                return Err("Project does not belong to this workspace.".into());
            }
            Ok(item)
        })
    }

    pub fn add_folder(&self, item: Folder) -> Result<Folder> {
        self.with(|db| {
            let project_exists = db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=? AND workspace_id=?)",
                params![item.project_id, item.workspace_id], |row| row.get::<_, bool>(0)).map_err(error)?;
            if !project_exists { return Err("Project does not belong to this workspace.".into()); }
            let changed = db.execute("INSERT INTO folders VALUES (?,?,?,?,?,?) ON CONFLICT(project_id,path) DO NOTHING",
                params![item.id,item.workspace_id,item.project_id,item.name,item.path,item.is_git]).map_err(error)?;
            if changed == 0 { return Err("This folder is already registered in the project.".into()); }
            Ok(item)
        })
    }

    pub fn folder(&self, workspace_id: &str, folder_id: &str) -> Result<Folder> {
        self.with(|db| db.query_row("SELECT id,workspace_id,project_id,name,path,is_git FROM folders WHERE id=? AND workspace_id=?",
            params![folder_id, workspace_id], folder).optional().map_err(error)?
            .ok_or_else(|| "Folder does not belong to this workspace.".into()))
    }

    pub fn workspace_folders(&self, workspace_id: &str) -> Result<Vec<Folder>> {
        self.workspace(workspace_id)?;
        self.with(|db| {
            rows(
                db,
                "SELECT id,workspace_id,project_id,name,path,is_git FROM folders
                 WHERE workspace_id=? ORDER BY lower(name),id",
                params![workspace_id],
                folder,
            )
        })
    }

    pub fn set_folder_is_git(
        &self,
        workspace_id: &str,
        folder_id: &str,
        is_git: bool,
    ) -> Result<Folder> {
        self.with(|db| {
            let changed = db
                .execute(
                    "UPDATE folders SET is_git=? WHERE id=? AND workspace_id=?",
                    params![is_git, folder_id, workspace_id],
                )
                .map_err(error)?;
            if changed == 0 {
                return Err("Folder does not belong to this workspace.".into());
            }
            db.query_row(
                "SELECT id,workspace_id,project_id,name,path,is_git FROM folders WHERE id=? AND workspace_id=?",
                params![folder_id, workspace_id],
                folder,
            )
            .map_err(error)
        })
    }

    pub fn folder_path_taken(&self, workspace_id: &str, path: &str) -> Result<bool> {
        self.with(|db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM folders WHERE workspace_id=? AND path=?)",
                params![workspace_id, path],
                |row| row.get(0),
            )
            .map_err(error)
        })
    }

    pub fn save_plan(
        &self,
        workspace_id: &str,
        plan_id: Option<String>,
        title: String,
        markdown: String,
        status: String,
    ) -> Result<String> {
        let title = required(&title, "Plan title", 150)?;
        validate_entry(&markdown, &status)?;
        self.workspace(workspace_id)?;
        self.with(|db| {
            if let Some(plan_id) = plan_id {
                let changed = db.execute("UPDATE plans SET title=?,markdown=?,status=? WHERE id=? AND workspace_id=?",
                    params![title,markdown,status,plan_id,workspace_id]).map_err(error)?;
                if changed == 0 { return Err("Plan does not belong to this workspace.".into()); }
                return Ok(plan_id);
            }
            let plan_id = id();
            db.execute("INSERT INTO plans VALUES (?,?,?,?,?)",
                params![plan_id,workspace_id,title,markdown,status]).map_err(error)?;
            Ok(plan_id)
        })
    }

    pub fn save_task(
        &self,
        workspace_id: &str,
        plan_id: &str,
        task_id: Option<String>,
        fields: [String; 3],
        details: TaskDetails,
    ) -> Result<String> {
        let [title, markdown, status] = fields;
        let title = required(&title, "Task title", 150)?;
        validate_entry(&markdown, &status)?;
        if details.acceptance.len() > 32_000 || details.dependencies.len() > 100 {
            return Err("Use up to 32,000 bytes of acceptance criteria and 100 dependencies.".into());
        }
        if let Some(provider) = &details.assigned_provider {
            crate::providers::Adapter::from_id(provider)?;
        }
        if let Some(folder) = &details.assigned_folder_id {
            self.folder(workspace_id, folder)?;
        }
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let belongs: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM plans WHERE id=? AND workspace_id=?)",
                params![plan_id, workspace_id],
                |row| row.get(0),
            ).map_err(error)?;
            if !belongs {
                return Err("Plan does not belong to this workspace.".into());
            }
            let task_id = if let Some(task_id) = task_id {
                let changed = tx.execute(
                    "UPDATE tasks SET title=?,markdown=?,status=?,acceptance=?,assigned_provider=?,assigned_folder_id=?
                     WHERE id=? AND plan_id=?",
                    params![title,markdown,status,details.acceptance,details.assigned_provider,details.assigned_folder_id,task_id,plan_id],
                ).map_err(error)?;
                if changed == 0 {
                    return Err("Task does not belong to this plan.".into());
                }
                task_id
            } else {
                let task_id = id();
                tx.execute(
                    "INSERT INTO tasks (id,plan_id,title,markdown,status,acceptance,assigned_provider,assigned_folder_id)
                     VALUES (?,?,?,?,?,?,?,?)",
                    params![task_id,plan_id,title,markdown,status,details.acceptance,details.assigned_provider,details.assigned_folder_id],
                ).map_err(error)?;
                task_id
            };
            tx.execute("DELETE FROM task_dependencies WHERE task_id=?", [&task_id]).map_err(error)?;
            for dependency in details.dependencies {
                let valid: bool = tx.query_row(
                    "WITH RECURSIVE ancestors(id) AS (
                        SELECT ?1 UNION SELECT dependency_id FROM task_dependencies JOIN ancestors
                            ON task_dependencies.task_id=ancestors.id
                     )
                     SELECT EXISTS(SELECT 1 FROM tasks JOIN plans ON plans.id=tasks.plan_id
                        WHERE tasks.id=?1 AND plans.workspace_id=?2)
                        AND NOT EXISTS(SELECT 1 FROM ancestors WHERE id=?3)",
                    params![dependency, workspace_id, task_id],
                    |row| row.get(0),
                ).map_err(error)?;
                if !valid {
                    return Err("Dependencies must belong to this workspace and cannot form a cycle.".into());
                }
                tx.execute("INSERT INTO task_dependencies VALUES (?,?) ON CONFLICT DO NOTHING",
                    params![task_id, dependency]).map_err(error)?;
            }
            tx.commit().map_err(error)?;
            Ok(task_id)
        })
    }

    pub fn task_for_launch(&self, workspace_id: &str, task_id: &str) -> Result<Task> {
        self.with(|db| {
            let mut item = db.query_row(
                "SELECT tasks.id,plan_id,tasks.title,tasks.markdown,tasks.status,acceptance,
                    assigned_provider,assigned_folder_id FROM tasks
                 JOIN plans ON plans.id=tasks.plan_id WHERE tasks.id=? AND plans.workspace_id=?",
                params![task_id, workspace_id], task,
            ).optional().map_err(error)?.ok_or("Task does not belong to this workspace.")?;
            task_dependencies(db, &mut item)?;
            let blocked: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_dependencies JOIN tasks ON tasks.id=dependency_id
                    WHERE task_id=? AND tasks.status<>'done')", [task_id], |row| row.get(0),
            ).map_err(error)?;
            if blocked {
                return Err("Complete the task's dependencies before launching an agent.".into());
            }
            Ok(item)
        })
    }

    pub fn add_worktree(&self, item: &Worktree) -> Result<()> {
        self.with(|db| {
            db.execute(
                "INSERT INTO worktrees VALUES (?,?,?,?,?)",
                params![
                    item.id,
                    item.folder_id,
                    item.path,
                    item.commit,
                    item.created_at
                ],
            )
            .map(|_| ())
            .map_err(error)
        })
    }

    pub fn remove_worktree(&self, worktree_id: &str, remove: impl FnOnce() -> Result<()>) -> Result<()> {
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let busy: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE worktree_id=? AND status='running')",
                [worktree_id],
                |row| row.get(0),
            ).map_err(error)?;
            if busy {
                return Err("Stop active runs using this worktree before removing it.".into());
            }
            tx.execute("UPDATE runs SET worktree_id=NULL WHERE worktree_id=?", [worktree_id])
                .map_err(error)?;
            if tx.execute("DELETE FROM worktrees WHERE id=?", [worktree_id]).map_err(error)? == 0 {
                return Err("This worktree was already removed.".into());
            }
            remove()?;
            tx.commit().map_err(error)
        })
    }

    pub fn save_profile(
        &self,
        workspace_id: &str,
        folder_id: &str,
        profile_id: Option<String>,
        fields: [String; 4],
    ) -> Result<String> {
        self.folder(workspace_id, folder_id)?;
        let [name, config, project, grep] = fields;
        let name = required(&name, "Profile name", 100)?;
        if [&config, &project, &grep]
            .iter()
            .any(|value| value.len() > 1024 || value.contains('\0'))
        {
            return Err("Playwright configuration fields must be at most 1024 bytes.".into());
        }
        if project.trim().starts_with('-') || grep.trim().starts_with('-') {
            return Err("Playwright project and title filter cannot start with '-'.".into());
        }
        self.with(|db| {
            if let Some(profile_id) = profile_id {
                let changed = db.execute("UPDATE test_profiles SET name=?,config=?,project=?,grep=? WHERE id=? AND folder_id=?",
                   params![name,config,project,grep,profile_id,folder_id]).map_err(error)?;
                if changed == 0 { return Err("Test profile does not belong to this folder.".into()); }
                return Ok(profile_id);
            }
            let profile_id = id();
            db.execute("INSERT INTO test_profiles VALUES (?,?,?,?,?,?)",
                params![profile_id,folder_id,name,config,project,grep]).map_err(error)?;
            Ok(profile_id)
        })
    }

    pub fn profile(&self, workspace_id: &str, profile_id: &str) -> Result<TestProfile> {
        self.with(|db| db.query_row("SELECT test_profiles.id,folder_id,test_profiles.name,config,project,grep
            FROM test_profiles JOIN folders ON folders.id=folder_id WHERE test_profiles.id=? AND workspace_id=?",
            params![profile_id,workspace_id], profile).optional().map_err(error)?
            .ok_or_else(|| "Test profile does not belong to this workspace.".into()))
    }

    pub fn worktree(&self, folder_id: &str, worktree_id: &str) -> Result<Worktree> {
        self.with(|db| db.query_row("SELECT id,folder_id,path,commit_hash,created_at FROM worktrees WHERE id=? AND folder_id=?",
            params![worktree_id,folder_id], |row| Ok(Worktree { id: row.get(0)?, folder_id: row.get(1)?,
                path: row.get(2)?, commit: row.get(3)?, created_at: row.get(4)? }))
            .optional().map_err(error)?.ok_or_else(|| "Worktree does not belong to this folder.".into()))
    }

    pub fn add_run(&self, item: &Run) -> Result<()> {
        self.with(|db| {
            db.execute(
                "INSERT INTO runs (id,workspace_id,folder_id,task_id,worktree_id,kind,provider,
            title,cwd,status,started_at) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    item.id,
                    item.workspace_id,
                    item.folder_id,
                    item.task_id,
                    item.worktree_id,
                    item.kind,
                    item.provider,
                    item.title,
                    item.cwd,
                    item.status,
                    item.started_at
                ],
            )
            .map(|_| ())
            .map_err(error)
        })
    }

    pub fn finish_run(
        &self,
        run_id: &str,
        status: &str,
        code: Option<i32>,
        report: Option<TestSummary>,
    ) -> Result<()> {
        let json = report
            .map(|summary| serde_json::to_string(&summary))
            .transpose()
            .map_err(error)?;
        self.with(|db| db.execute("UPDATE runs SET status=?,finished_at=?,exit_code=?,report=? WHERE id=? AND status='running'",
            params![status,now(),code,json,run_id]).map(|_| ()).map_err(error))
    }

    pub fn run(&self, workspace_id: &str, run_id: &str) -> Result<Run> {
        self.with(|db| {
            db.query_row(
                &format!("SELECT {RUN_FIELDS} FROM runs WHERE id=? AND workspace_id=?"),
                params![run_id, workspace_id],
                run,
            )
            .optional()
            .map_err(error)?
            .ok_or_else(|| "Run does not belong to this workspace.".into())
        })
    }

    pub fn event(&self, run_id: &str, stream: &str, kind: &str, message: &str) -> Result<RunEvent> {
        self.with(|db| {
            let created_at = now();
            let sequence = db.query_row("INSERT INTO run_events (run_id,stream,kind,message,created_at)
                VALUES (?,?,?,?,?) RETURNING sequence", params![run_id,stream,kind,message,created_at],
                |row| row.get::<_, i64>(0)).map_err(error)?;
            db.execute("DELETE FROM run_events WHERE run_id=? AND sequence < (
               SELECT sequence FROM run_events WHERE run_id=? ORDER BY sequence DESC LIMIT 1 OFFSET 499)",
               params![run_id,run_id]).map_err(error)?;
            Ok(RunEvent { sequence, run_id: run_id.into(), stream: stream.into(), kind: kind.into(),
                message: message.into(), created_at })
        })
    }

    pub fn events(&self, workspace_id: &str, run_id: &str) -> Result<Vec<RunEvent>> {
        self.run(workspace_id, run_id)?;
        self.with(|db| {
            rows(
                db,
                "SELECT sequence,run_id,stream,kind,message,created_at FROM run_events
            WHERE run_id=? ORDER BY sequence",
                [run_id],
                |row| {
                    Ok(RunEvent {
                        sequence: row.get(0)?,
                        run_id: row.get(1)?,
                        stream: row.get(2)?,
                        kind: row.get(3)?,
                        message: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                },
            )
        })
    }

    pub fn enable_hook(&self, folder_id: &str) -> Result<()> {
        self.with(|db| {
            db.execute(
                "INSERT INTO hook_folders VALUES (?) ON CONFLICT DO NOTHING",
                [folder_id],
            )
            .map(|_| ())
            .map_err(error)
        })
    }

    pub fn hook_folders(&self) -> Result<Vec<Folder>> {
        self.with(|db| {
            rows(
                db,
                "SELECT id,workspace_id,project_id,name,path,is_git
            FROM folders JOIN hook_folders ON folder_id=id",
                [],
                folder,
            )
        })
    }

    pub fn ingest_hook(
        &self,
        folder: &Folder,
        receipt: &str,
        event: &HookEvent,
    ) -> Result<Option<RunChange>> {
        if event.session.is_empty() || event.session.len() > 640 || receipt.len() > 64 {
            return Ok(None);
        }
        let (kind, message, finished) = match event.event.as_str() {
            "sessionStart" => ("session", "Cursor IDE session started.", None),
            "beforeSubmitPrompt" => ("session", "Cursor IDE started a turn.", None),
            "postToolUse" => ("activity", "Cursor IDE completed a tool call.", None),
            "stop" | "sessionEnd" => (
                "status",
                if event.event == "stop" {
                    "Cursor IDE turn ended."
                } else {
                    "Cursor IDE session ended."
                },
                Some(match event.reason.as_str() {
                    "completed" => "succeeded",
                    "error" => "failed",
                    "aborted" => "cancelled",
                    _ => "interrupted",
                }),
            ),
            _ => return Ok(None),
        };
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let created_at = now();
            let existing: Option<String> = tx.query_row("SELECT run_id FROM hook_sessions WHERE folder_id=? AND session=?",
                params![folder.id,event.session], |row| row.get(0)).optional().map_err(error)?;
            let run_id = if let Some(run_id) = existing { run_id } else {
                if event.event == "sessionEnd" { return Ok(None); }
                let run_id = id();
                tx.execute("INSERT INTO runs (id,workspace_id,folder_id,kind,provider,title,cwd,status,started_at)
                    VALUES (?,?,?,'agent','cursor_ide','Cursor IDE session',?,'running',?)",
                    params![run_id,folder.workspace_id,folder.id,folder.path,created_at]).map_err(error)?;
                tx.execute("INSERT INTO hook_sessions VALUES (?,?,?)", params![folder.id,event.session,run_id]).map_err(error)?;
                run_id
            };
            let sequence = tx.query_row("INSERT INTO run_events (run_id,stream,kind,message,created_at,source_id)
                VALUES (?,'hook',?,?,?,?) ON CONFLICT DO NOTHING RETURNING sequence",
                params![run_id,kind,message,created_at,receipt], |row| row.get::<_, i64>(0)).optional().map_err(error)?;
            let Some(sequence) = sequence else { return Ok(None); };
            if let Some(status) = finished {
                tx.execute("UPDATE runs SET status=?, finished_at=? WHERE id=? AND status IN ('running','interrupted')",
                    params![status,created_at,run_id]).map_err(error)?;
            } else if event.event == "beforeSubmitPrompt" {
                tx.execute("UPDATE runs SET status='running', finished_at=NULL WHERE id=?",
                    [&run_id]).map_err(error)?;
            }
            tx.execute("DELETE FROM run_events WHERE run_id=? AND sequence < (
               SELECT sequence FROM run_events WHERE run_id=? ORDER BY sequence DESC LIMIT 1 OFFSET 499)",
               params![run_id,run_id]).map_err(error)?;
            tx.commit().map_err(error)?;
            Ok(Some(RunChange { workspace_id: folder.workspace_id.clone(), run_id: run_id.clone(),
                event: Some(RunEvent { sequence, run_id, stream: "hook".into(), kind: kind.into(),
                    message: message.into(), created_at }) }))
        })
    }

    pub fn add_release(&self, item: &Release) -> Result<()> {
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let changed = tx
                .execute(
                    "INSERT INTO releases (id,workspace_id,name,created_at,require_tests) VALUES (?,?,?,?,?)
                ON CONFLICT(workspace_id,name) DO NOTHING",
                    params![item.id, item.workspace_id, item.name, item.created_at, item.require_tests],
                )
                .map_err(error)?;
            if changed == 0 {
                return Err("A manifest with that name already exists in this workspace.".into());
            }
            for pin in &item.pins {
                tx.execute(
                    "INSERT INTO release_pins (release_id,workspace_id,folder_id,commit_hash,version,migration_version,test_profile)
                     VALUES (?,?,?,?,?,?,?)",
                    params![item.id, item.workspace_id, pin.folder_id, pin.commit, pin.version, pin.migration_version,
                        pin.test_profile.as_ref().map(serde_json::to_string).transpose().map_err(error)?],
                )
                .map_err(error)?;
            }
            release_event(&tx, &item.id, "candidate_created", &item.name)?;
            tx.commit().map_err(error)
        })
    }

    pub fn release(&self, workspace_id: &str, release_id: &str) -> Result<Release> {
        self.with(|db| {
            let mut item = db
                .query_row(
                    "SELECT id,workspace_id,name,created_at,staging_approved_at,staging_evidence,
                production_approved_at,require_tests FROM releases WHERE id=? AND workspace_id=?",
                    params![release_id, workspace_id],
                    release,
                )
                .optional()
                .map_err(error)?
                .ok_or("Manifest does not belong to this workspace.")?;
            item.pins = pins(db, release_id)?;
            Ok(item)
        })
    }

    pub fn unverified_pins(&self, release: &Release) -> Result<Vec<Pin>> {
        if !release.require_tests {
            return Ok(Vec::new());
        }
        self.with(|db| {
            let mut query = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM runs WHERE workspace_id=? AND folder_id=?
                AND kind='test' AND status='succeeded' AND json_extract(report,'$.verifiedCommit')=?
                AND json_extract(report,'$.profile')=? AND json_extract(report,'$.passed')>0
                AND json_extract(report,'$.failed')=0 AND json_extract(report,'$.flaky')=0
                AND json_extract(report,'$.reportSaved')=1)").map_err(error)?;
            let mut missing = Vec::new();
            for pin in &release.pins {
                let Some(profile) = pin.test_profile.as_ref() else { missing.push(pin.clone()); continue; };
                let profile_json = serde_json::to_string(profile).map_err(error)?;
                let verified = query.query_row(params![release.workspace_id,pin.folder_id,pin.commit,profile_json],
                    |row| row.get::<_, bool>(0)).map_err(error)?;
                if !verified { missing.push(pin.clone()); }
            }
            Ok(missing)
        })
    }

    pub fn dispatches(&self, workspace_id: &str, release_id: &str) -> Result<Vec<Dispatch>> {
        self.release(workspace_id, release_id)?;
        self.with(|db| {
            rows(
                db,
                &format!(
                    "SELECT {DISPATCH_FIELDS} FROM ci_dispatches WHERE release_id=?
            ORDER BY created_at DESC,id"
                ),
                [release_id],
                dispatch,
            )
        })
    }

    pub fn dispatch(
        &self,
        workspace_id: &str,
        release_id: &str,
        dispatch_id: &str,
    ) -> Result<Dispatch> {
        self.with(|db| {
            db.query_row(
                &format!(
                    "SELECT {DISPATCH_FIELDS} FROM ci_dispatches
            JOIN releases ON releases.id=ci_dispatches.release_id
            WHERE ci_dispatches.id=? AND release_id=? AND workspace_id=?"
                ),
                params![dispatch_id, release_id, workspace_id],
                dispatch,
            )
            .optional()
            .map_err(error)?
            .ok_or_else(|| "Dispatch does not belong to this workspace and manifest.".into())
        })
    }

    pub fn save_workflow_run(&self, dispatch_id: &str, run: &WorkflowRun) -> Result<()> {
        self.with(|db| db.execute("UPDATE ci_dispatches SET remote_status=?,remote_conclusion=?,remote_updated_at=?
            WHERE id=? AND status='accepted' AND remote_run_id=? AND (remote_updated_at IS NULL OR remote_updated_at < ?)",
            params![run.status,run.conclusion,run.updated_at,dispatch_id,run.id,run.updated_at]).map(|_| ()).map_err(error))
    }

    pub fn reconcile_workflow_run(&self, dispatch_id: &str, run_id: i64) -> Result<()> {
        self.with(|db| {
            db.execute("UPDATE ci_dispatches SET status='accepted',remote_run_id=?,detail='GitHub run matched the dispatch ID.'
                WHERE id=? AND status IN ('accepted','unknown') AND remote_run_id IS NULL",
                params![run_id,dispatch_id]).map_err(error)?;
            Ok(())
        })
    }

    pub fn save_deployment(
        &self, release_id: &str, evidence: &DeploymentEvidence, production: bool,
    ) -> Result<()> {
        let payload = serde_json::to_string(evidence).map_err(error)?;
        let (column, event) = if production {
            ("production_result", "production_verified")
        } else {
            ("staging_result", "staging_verified")
        };
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let changed = tx.execute(&format!("UPDATE ci_dispatches SET {column}=?
                WHERE id=? AND release_id=? AND status='accepted' AND remote_run_id=? AND {column} IS NULL"),
                params![payload,evidence.dispatch_id,release_id,evidence.run_id]).map_err(error)?;
            if changed > 0 {
                release_event(&tx, release_id, event, &format!("GitHub deployment {} · run {}", evidence.deployment_id, evidence.run_id))?;
            }
            tx.commit().map_err(error)
        })
    }

    pub fn release_events(&self, workspace_id: &str, release_id: &str) -> Result<Vec<ReleaseEvent>> {
        self.release(workspace_id, release_id)?;
        self.with(|db| rows(db, "SELECT sequence,kind,detail,created_at FROM release_events
            WHERE release_id=? ORDER BY sequence DESC", [release_id], |row| Ok(ReleaseEvent {
                sequence: row.get(0)?, kind: row.get(1)?, detail: row.get(2)?, created_at: row.get(3)?,
            })))
    }

    pub fn reserve_dispatch(&self, release_id: &str, item: &Dispatch) -> Result<()> {
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let inserted = tx.execute("INSERT INTO ci_dispatches (id,release_id,provider,target,workflow,workflow_ref,status,created_at,promote)
                VALUES (?,?,?,?,?,?,'submitting',?,?) ON CONFLICT DO NOTHING",
                params![item.id,release_id,item.provider,item.target,item.workflow,item.workflow_ref,item.created_at,item.promote]).map_err(error)?;
            if inserted == 0 { return Err("This staging request is already in progress, accepted, or awaiting confirmation. Check GitHub Actions.".into()); }
            release_event(&tx, release_id, "dispatch_requested", &format!("{} · {} · {}", item.workflow, item.workflow_ref, item.target))?;
            tx.commit().map_err(error)
        })
    }

    pub fn complete_dispatch(
        &self,
        dispatch_id: &str,
        status: &str,
        detail: &str,
        remote_run_id: Option<i64>,
    ) -> Result<()> {
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            let changed = tx.execute(
                "UPDATE ci_dispatches SET status=?,detail=?,remote_run_id=? WHERE id=? AND status='submitting'",
                params![status, detail, remote_run_id, dispatch_id],
            ).map_err(error)?;
            if changed > 0 {
                let release_id: String = tx.query_row("SELECT release_id FROM ci_dispatches WHERE id=?",
                    [dispatch_id], |row| row.get(0)).map_err(error)?;
                release_event(&tx, &release_id, status, detail)?;
            }
            tx.commit().map_err(error)
        })
    }

    pub fn approve_release(
        &self,
        workspace_id: &str,
        release_id: &str,
        step: &str,
    ) -> Result<()> {
        if step != "staging" {
            return Err("Approve production in the protected GitHub environment using the staging evidence from that workflow.".into());
        }
        self.with(|db| {
            let tx = db.transaction().map_err(error)?;
            if tx
                .execute("UPDATE releases SET staging_approved_at=? WHERE id=? AND workspace_id=? AND staging_approved_at IS NULL",
                    params![now(), release_id, workspace_id])
                .map_err(error)?
                == 0
            {
                return Err(
                    "This release step is unavailable or has already been completed.".into(),
                );
            }
            release_event(&tx, release_id, "staging_approved", "Local staging approval")?;
            tx.commit().map_err(error)
        })
    }
}

fn release_event(db: &Connection, release_id: &str, kind: &str, detail: &str) -> Result<()> {
    db.execute("INSERT INTO release_events (release_id,kind,detail,created_at) VALUES (?,?,?,?)",
        params![release_id,kind,detail,now()]).map_err(error)?;
    Ok(())
}

fn workspace_kind(kind: &str) -> Result<String> {
    if !["Company", "Client", "Personal", "Open source", "Other"].contains(&kind) {
        return Err("Select a workspace type.".into());
    }
    Ok(kind.to_owned())
}

fn validate_entry(markdown: &str, status: &str) -> Result<()> {
    if !["todo", "in_progress", "done"].contains(&status) {
        return Err("Select a valid status.".into());
    }
    if markdown.len() > 250_000 {
        return Err("Markdown must be at most 250 KB.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_workspaces_and_projects() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store.sqlite3")).unwrap();
        let workspace = store
            .create_workspace("Studio North".into(), "Company".into())
            .unwrap();
        let project = store
            .create_project(workspace.id.clone(), "Platform".into())
            .unwrap();
        let renamed = store
            .rename_workspace(workspace.id.clone(), "Studio South".into(), "Client".into())
            .unwrap();
        assert_eq!(renamed.name, "Studio South");
        assert_eq!(renamed.kind, "Client");
        assert_eq!(store.workspace(&workspace.id).unwrap().name, "Studio South");
        let sibling = store
            .create_project(workspace.id.clone(), "Mobile".into())
            .unwrap();
        let project = store
            .rename_project(workspace.id.clone(), project.id.clone(), "Core".into())
            .unwrap();
        assert_eq!(project.name, "Core");
        assert!(store
            .rename_project(workspace.id.clone(), sibling.id.clone(), "Core".into())
            .is_err());
        assert!(store
            .rename_project("missing".into(), project.id.clone(), "Elsewhere".into())
            .is_err());
        assert!(store
            .rename_workspace("missing".into(), "Gone".into(), "Personal".into())
            .is_err());
    }

    #[test]
    fn migrates_existing_dispatch_receipts_without_losing_approvals() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("vibeops.sqlite3");
        let db = Connection::open(&db_path).unwrap();
        for migration in [SCHEMA, HOOK_SCHEMA, CI_SCHEMA, RELEASE_GATE_SCHEMA] {
            db.execute_batch(migration).unwrap();
        }
        db.execute_batch(
            "
            INSERT INTO workspaces VALUES ('workspace','Legacy workspace','Personal');
            INSERT INTO releases VALUES ('release','workspace','Legacy release','2026-12-01',
                '2026-12-01',NULL,NULL,0);
            INSERT INTO ci_dispatches VALUES ('dispatch','release','vercel','staging-project',
                'team/repo/staging.yml','main','accepted','2026-12-01',
                'GitHub accepted the request. Workflow run 2048.');
            INSERT INTO ci_dispatches VALUES ('unknown','release','vercel','other-project',
                'team/repo/staging.yml','main','accepted','2026-12-01',
                'GitHub accepted the request. Check GitHub Actions for the run result.');
        ",
        )
        .unwrap();
        drop(db);
        let store = Store::open(&db_path).unwrap();
        let release = store.release("workspace", "release").unwrap();
        assert_eq!(release.staging_approved_at.as_deref(), Some("2026-12-01"));
        assert_eq!(
            store
                .dispatch("workspace", "release", "dispatch")
                .unwrap()
                .remote_run_id,
            Some(2048)
        );
        assert_eq!(
            store
                .dispatch("workspace", "release", "unknown")
                .unwrap()
                .remote_run_id,
            None
        );
    }
}
