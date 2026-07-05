// Copyright 2026 The Jujutsu Authors
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![expect(missing_docs)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use chrono::TimeZone as _;
use futures::TryStreamExt as _;
use jj_lib::backend::CommitId;
use jj_lib::repo::ReadonlyRepo;
use jj_lib::repo::Repo as _;
use jj_lib::repo::StoreFactories;
use jj_lib::revset;
use jj_lib::revset::RevsetDiagnostics;
use jj_lib::revset::RevsetExtensions;
use jj_lib::revset::RevsetParseContext;
use jj_lib::revset::RevsetWorkspaceContext;
use jj_lib::revset::SymbolResolver;
use jj_lib::settings::UserSettings;
use jj_lib::workspace::DefaultWorkspaceLoaderFactory;
use jj_lib::workspace::Workspace;
use jj_lib::workspace::WorkspaceLoaderFactory as _;
use jj_lib::workspace::default_working_copy_factories;

use crate::cli_util::default_ignored_remote_name;
use crate::cli_util::find_workspace_dir;
use crate::cli_util::load_fileset_aliases;
use crate::cli_util::load_revset_aliases;
use crate::cli_util::map_workspace_load_error;
use crate::command_error::CommandError;
use crate::command_error::print_parse_diagnostics;
use crate::config::ConfigEnv;
use crate::config::config_from_environment;
use crate::config::default_config_layers;
use crate::config::default_config_migrations;
use crate::ui::Ui;

pub struct ExportWorkspace {
    pub workspace: Workspace,
    pub repo: Arc<ReadonlyRepo>,
    pub commit_ids: Vec<CommitId>,
}

pub async fn load_export_workspace(
    ui: &Ui,
    workspace_path: &Path,
    revsets: &[String],
) -> Result<ExportWorkspace, CommandError> {
    let workspace_path = workspace_path
        .canonicalize()
        .unwrap_or_else(|_| workspace_path.to_owned());
    let workspace_root = find_workspace_dir(&workspace_path);

    let mut config_env = ConfigEnv::from_environment();
    let mut raw_config = config_from_environment(default_config_layers());
    config_env.reload_system_config(&mut raw_config)?;
    config_env.reload_user_config(&mut raw_config)?;

    let loader = DefaultWorkspaceLoaderFactory
        .create(workspace_root)
        .map_err(|err| map_workspace_load_error(err, Some(&workspace_path.to_string_lossy())))?;
    config_env.reset_repo_path(loader.repo_path());
    config_env.reload_repo_config(ui, &mut raw_config)?;
    config_env.reset_workspace_path(loader.workspace_root());
    config_env.reload_workspace_config(ui, &mut raw_config)?;

    let mut config = config_env.resolve_config(&raw_config)?;
    jj_lib::config::migrate(&mut config, &default_config_migrations())?;
    let settings = UserSettings::from_config(config)?;
    let workspace = loader
        .load(
            &settings,
            &StoreFactories::default(),
            &default_working_copy_factories(),
        )
        .map_err(|err| map_workspace_load_error(err, Some(&workspace_path.to_string_lossy())))?;
    let repo = workspace.repo_loader().load_at_head().await?;
    let commit_ids = resolve_revsets(ui, &workspace, repo.as_ref(), revsets)?;

    Ok(ExportWorkspace {
        workspace,
        repo,
        commit_ids,
    })
}

fn resolve_revsets(
    ui: &Ui,
    workspace: &Workspace,
    repo: &ReadonlyRepo,
    revsets: &[String],
) -> Result<Vec<CommitId>, CommandError> {
    let settings = workspace.settings();
    let fileset_aliases_map = load_fileset_aliases(ui, settings.config())?;
    let revset_aliases_map = load_revset_aliases(ui, settings.config())?;
    let extensions = RevsetExtensions::default();
    let workspace_context = RevsetWorkspaceContext {
        path_converter: &jj_lib::repo_path::RepoPathUiConverter::Fs {
            cwd: workspace.workspace_root().to_owned(),
            base: workspace.workspace_root().to_owned(),
        },
        workspace_name: workspace.workspace_name(),
    };
    let now = if let Some(timestamp) = settings.commit_timestamp() {
        chrono::Local
            .timestamp_millis_opt(timestamp.timestamp.0)
            .unwrap()
    } else {
        chrono::Local::now()
    };
    let context = RevsetParseContext {
        aliases_map: &revset_aliases_map,
        local_variables: HashMap::new(),
        user_email: settings.user_email(),
        date_pattern_context: now.into(),
        default_ignored_remote: default_ignored_remote_name(repo.store()),
        fileset_aliases_map: &fileset_aliases_map,
        extensions: &extensions,
        workspace: Some(workspace_context),
    };
    let symbol_resolver = SymbolResolver::new(repo, extensions.symbol_resolvers());
    let revsets = if revsets.is_empty() {
        vec!["all()".to_owned()]
    } else {
        revsets.to_vec()
    };
    let mut ids = indexmap::IndexSet::new();
    for revset_text in revsets {
        let mut diagnostics = RevsetDiagnostics::new();
        let expression = revset::parse(&mut diagnostics, &revset_text, &context)?;
        print_parse_diagnostics(ui, "In revset expression", &diagnostics)?;
        let resolved = expression.resolve_user_expression(repo, &symbol_resolver)?;
        let mut stream = resolved.evaluate(repo)?.stream();
        while let Some(commit_id) = pollster::block_on(stream.try_next())? {
            ids.insert(commit_id);
        }
    }
    Ok(ids.into_iter().collect())
}
