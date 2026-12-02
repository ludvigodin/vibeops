use crate::{
    git,
    model::{id, now, required, Pin, PinInput, Release, Result},
    store::Store,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    GithubActions,
    Vercel,
    Supabase,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Staging,
    Production,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CiPreview {
    provider: Provider,
    environment: Environment,
    target: String,
    release_id: String,
    manifest: String,
    commits: Vec<Pin>,
    approved: bool,
    mode: &'static str,
}

impl Provider {
    pub fn key(self) -> &'static str {
        match self {
            Self::GithubActions => "github-actions",
            Self::Vercel => "vercel",
            Self::Supabase => "supabase",
        }
    }

    // Shared local request contract for future environment-specific dispatch adapters.
    pub fn preview(
        self,
        release: Release,
        environment: Environment,
        target: &str,
    ) -> Result<CiPreview> {
        let target = required(target, "Remote target", 250)?;
        if target.starts_with('-')
            || target.contains("..")
            || target
                .bytes()
                .any(|byte| !byte.is_ascii_alphanumeric() && !b"-_./".contains(&byte))
        {
            return Err(
                "Enter a provider target identifier such as owner/repo or project-id.".into(),
            );
        }
        let approved = match environment {
            Environment::Staging => release.staging_approved_at.is_some(),
            Environment::Production => release.production_approved_at.is_some(),
        };
        Ok(CiPreview {
            provider: self,
            environment,
            target,
            release_id: release.id,
            manifest: release.name,
            commits: release.pins,
            approved,
            mode: "dry_run_only",
        })
    }
}

pub fn create(
    store: &Store,
    workspace_id: &str,
    name: &str,
    inputs: Vec<PinInput>,
    require_tests: bool,
) -> Result<Release> {
    let name = required(name, "Manifest name", 100)?;
    store.workspace(workspace_id)?;
    if inputs.is_empty() || inputs.len() > 100 {
        return Err("Select between one and 100 repositories to pin.".into());
    }
    let mut seen = BTreeSet::new();
    let mut pins = Vec::new();
    for pin in inputs {
        if !seen.insert(pin.folder_id.clone()) {
            return Err("Each folder can be pinned once per manifest.".into());
        }
        let folder = store.folder(workspace_id, &pin.folder_id)?;
        let commit = git::resolve(&git::repo_path(&folder)?, &pin.commit)?;
        let test_profile = pin.test_profile_id.as_deref().map(|id| store.profile(workspace_id, id)).transpose()?;
        if test_profile.as_ref().is_some_and(|profile| profile.folder_id != folder.id || !profile.grep.trim().is_empty()) {
            return Err("Select an unfiltered Playwright profile registered to the repository.".into());
        }
        if require_tests && test_profile.is_none() {
            return Err("Select a required Playwright profile for each pinned repository.".into());
        }
        pins.push(Pin {
            folder_id: pin.folder_id,
            commit,
            version: if pin.version.trim().is_empty() { name.clone() } else { required(&pin.version, "Project version", 100)? },
            migration_version: if pin.migration_version.trim().is_empty() { String::new() } else {
                required(&pin.migration_version, "Migration version", 100)?
            },
            test_profile,
        });
    }
    let release = Release {
        id: id(),
        workspace_id: workspace_id.into(),
        name,
        created_at: now(),
        pins,
        require_tests,
        staging_approved_at: None,
        staging_evidence: None,
        production_approved_at: None,
    };
    store.add_release(&release)?;
    Ok(release)
}

pub fn approve(
    store: &Store,
    workspace_id: &str,
    release_id: &str,
    step: &str,
) -> Result<()> {
    let release = store.release(workspace_id, release_id)?;
    check_tests(store, &release)?;
    for pin in &release.pins {
        let folder = store.folder(workspace_id, &pin.folder_id)?;
        let path = git::repo_path(&folder)?;
        git::resolve(&path, &pin.commit)?;
    }
    store.approve_release(workspace_id, release_id, step)
}

pub fn check_tests(store: &Store, release: &Release) -> Result<()> {
    let missing = store.unverified_pins(release)?.len();
    if missing == 0 {
        Ok(())
    } else {
        Err(format!("{missing} pinned repositories still need a clean passing Playwright run at their exact commit."))
    }
}

pub fn update_secret(
    workspace_id: &str,
    provider: Provider,
    environment: Environment,
    secret: Option<String>,
) -> Result<()> {
    if matches!(environment, Environment::Production) && secret.is_some() {
        return Err("Configure production secrets in the protected CI environment.".into());
    }
    let account = keychain_account(workspace_id, provider, environment);
    platform_keychain(&account, secret.map(Zeroizing::new))
}

#[cfg(target_os = "macos")]
fn platform_keychain(account: &str, secret: Option<Zeroizing<String>>) -> Result<()> {
    use security_framework::passwords::{delete_generic_password, set_generic_password};

    match secret {
        Some(secret) if secret.trim().is_empty() || secret.len() > 8192 => {
            Err("Enter a credential of up to 8192 bytes.".into())
        }
        Some(secret) => set_generic_password(KEYCHAIN_SERVICE, account, secret.as_bytes())
            .map_err(|cause| format!("macOS Keychain could not save the credential: {cause}")),
        None => match delete_generic_password(KEYCHAIN_SERVICE, account) {
            Ok(()) => Ok(()),
            Err(cause) if cause.code() == -25300 => Ok(()), // errSecItemNotFound
            Err(cause) => Err(format!(
                "macOS Keychain could not remove the credential: {cause}"
            )),
        },
    }
}

#[cfg(not(target_os = "macos"))]
fn platform_keychain(_account: &str, _secret: Option<Zeroizing<String>>) -> Result<()> {
    Err("Credential storage is available on macOS in this build.".into())
}

#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "app.vibeops.desktop.ci";

fn keychain_account(workspace_id: &str, provider: Provider, environment: Environment) -> String {
    let stage = match environment {
        Environment::Staging => "staging",
        Environment::Production => "production",
    };
    format!("{workspace_id}/{}/{stage}", provider.key())
}

#[cfg(target_os = "macos")]
pub fn staging_credential(workspace_id: &str) -> Result<Zeroizing<Vec<u8>>> {
    use security_framework::passwords::get_generic_password;
    get_generic_password(
        KEYCHAIN_SERVICE,
        &keychain_account(workspace_id, Provider::GithubActions, Environment::Staging),
    )
    .map(Zeroizing::new)
    .map_err(|cause| {
        if cause.code() == -25300 {
            "Save a GitHub Actions staging credential in Integrations first.".into()
        } else {
            format!("macOS Keychain could not read the staging credential: {cause}")
        }
    })
}

#[cfg(not(target_os = "macos"))]
pub fn staging_credential(_workspace_id: &str) -> Result<Zeroizing<Vec<u8>>> {
    Err("Staging dispatch requires macOS Keychain in this build.".into())
}
