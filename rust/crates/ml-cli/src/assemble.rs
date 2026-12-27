//! Putting a runtime together from the settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ml_exec::Sandbox;
use ml_exec::sandbox::{self, Limits, Unavailable, Unconfined};
use ml_policy::Gate;
use ml_protocol::{Object, Secrets, Slots, object};
use ml_provider::http::Http;
use ml_provider::scripted::Scripted;
use ml_provider::{Caller, Provider};
use ml_runtime::settings::Confinement;
use ml_runtime::{Parts, Runtime, Settings, builtins};
use ml_server::auth::Auth;
use ml_store::Store;

/// Everything as the settings want it.
pub fn runtime(settings: Settings) -> Result<Runtime, String> {
    let provider: Arc<dyn Provider> = if settings.fake_llm {
        Arc::new(Scripted::demo())
    } else {
        Arc::new(Http::new(
            settings.base_url.as_deref(),
            settings.api_key.clone(),
        )?)
    };
    let sandbox = confinement(&settings)?;
    assemble(settings, provider, sandbox)
}

/// Commands on the host only if the operator says so. Whoever starts this program where
/// commands cannot be confined should not find out by accident.
fn confinement(settings: &Settings) -> Result<Arc<dyn Sandbox>, String> {
    let sandbox = detect(settings);
    if settings.sandbox != Confinement::Off && !sandbox.confined() {
        return Err(format!(
            "commands cannot be confined on this machine: {}. Set MINILOOP_SANDBOX=off to run them on the host \
             with all rights of this user.",
            sandbox.describe()
        ));
    }
    Ok(sandbox)
}

fn detect(settings: &Settings) -> Arc<dyn Sandbox> {
    let allow_network = match settings.sandbox {
        Confinement::Off => return Arc::new(Unconfined),
        Confinement::On => false,
        Confinement::Network => true,
    };
    let Some(home) = std::env::home_dir() else {
        let reason =
            "the home directory is unknown, so credentials in it cannot be protected".to_owned();
        return Arc::new(Unavailable { reason });
    };
    let mut unreadable = sandbox::credential_paths(&home);
    unreadable.extend(own_files(settings));
    let limits = Limits {
        unreadable,
        allow_network,
        ..Limits::default()
    };
    sandbox::detect(&settings.workspace_root, limits)
}

/// The files in which this program keeps the conversations of everybody. No command has to do
/// with them.
fn own_files(settings: &Settings) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Some(database) = &settings.state_db {
        // SQLite writes to files beside the database first.
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = database.clone().into_os_string();
            file.push(suffix);
            files.push(PathBuf::from(file));
        }
    }
    files.extend(settings.recordings());
    let features = &settings.features;
    files.extend(features.user_resources_root.clone());
    files.extend(features.memory_root.clone());
    files.extend(features.skills_dir.clone());
    if features.all {
        files.push(settings.workspace_root.join(".memory"));
    }
    files
}

fn assemble(
    settings: Settings,
    provider: Arc<dyn Provider>,
    sandbox: Arc<dyn Sandbox>,
) -> Result<Runtime, String> {
    let readable = |(name, value): (std::ffi::OsString, std::ffi::OsString)| {
        Some((name.into_string().ok()?, value.into_string().ok()?))
    };
    let secrets = Secrets::from_environment(std::env::vars_os().filter_map(readable));
    let open = |path: &Path| {
        Store::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))
    };
    let store = settings.state_db.as_deref().map(open).transpose()?;
    Runtime::new(Parts {
        caller: Caller {
            provider,
            slots: Slots::new(settings.max_concurrent_llm),
            fallback_model: settings.fallback_model.clone(),
            show_progress: true,
            secrets: secrets.clone(),
        },
        tools: builtins::tools(),
        gate: Gate::default(),
        limits: ml_policy::stuck::Limits::default(),
        secrets,
        sandbox,
        store,
        build: env!("MINILOOP_BUILD").to_owned(),
        settings,
    })
    .map_err(|error| format!("cannot start: {error}"))
}

/// What would run with these settings. Needs neither a credential nor a confinement, so
/// that one can find out what is missing.
pub fn describe(mut settings: Settings, auth: &Auth) -> Result<Object, String> {
    // Looking must not create a database or a directory for recordings.
    let shown = settings.to_json();
    let is_stored = settings.state_db.take().is_some();
    settings.trajectories = false;
    settings.features.inspect = true;
    let sandbox = detect(&settings);
    let runtime = assemble(settings, Arc::new(Scripted::demo()), sandbox)?;
    let mut tools: Vec<&str> = runtime.tools().names().collect();
    tools.sort_unstable();
    let mut posture = runtime.posture(auth.is_configured());
    if is_stored {
        posture.insert("state_store", "SQLiteStateStore");
        posture.insert("action_journal", "DurableActionJournal");
    }
    posture.insert("trajectories", shown.get("trajectory_enabled"));
    Ok(object! {
        "build" => runtime.build(),
        "settings" => shown,
        "extensions"=>object!{
            "assistant"=>runtime.settings().features.assistant,
            "verify"=>runtime.settings().features.verify,
            "improve"=>runtime.settings().features.improve,
            "mcp_configured"=>runtime.settings().features.mcp.is_some(),
        },
        "tools" => tools.into_iter().collect::<ml_protocol::Json>(),
        "posture" => posture,
        "problems" => runtime.problems().iter().map(String::as_str).collect::<ml_protocol::Json>(),
    })
}
