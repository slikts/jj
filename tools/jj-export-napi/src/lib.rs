use std::collections::HashSet;
use std::path::Path;

use jj_lib::backend::TreeId;
use jj_lib::backend::TreeValue;
use jj_lib::export_proto;
use jj_lib::matchers::EverythingMatcher;
use jj_lib::object_id::ObjectId as _;
use jj_lib::repo::Repo as _;
use jj_lib::repo_path::RepoPath;
use jj_lib::tree::Tree;
use napi::bindgen_prelude::Buffer;
use napi_derive::napi;
use prost::Message as _;

#[napi(object)]
pub struct ExportRecord {
    pub kind: String,
    pub category: String,
    pub object_id: Option<Buffer>,
    pub name: Option<String>,
    pub path: Option<String>,
    pub bytes: Buffer,
}

#[derive(Debug, thiserror::Error)]
enum ExportError {
    #[error("commit {commit_id} has a conflicted root tree; conflict export is planned separately")]
    ConflictedRoot { commit_id: String },
    #[error(
        "tree {tree_id} contains submodule entry at {path}; submodule export is planned separately"
    )]
    Submodule { tree_id: String, path: String },
    #[error(transparent)]
    Backend(#[from] jj_lib::backend::BackendError),
    #[error("{0}")]
    Command(String),
}

impl From<ExportError> for napi::Error {
    fn from(err: ExportError) -> Self {
        napi::Error::from_reason(err.to_string())
    }
}

#[napi(js_name = "exportRepo")]
pub fn export_repo(
    repo_path: String,
    revsets: Option<Vec<String>>,
) -> napi::Result<Vec<ExportRecord>> {
    let ui = jj_cli::ui::Ui::null();
    let revsets = revsets.unwrap_or_default();
    let export = pollster::block_on(jj_cli::export::load_export_workspace(
        &ui,
        Path::new(&repo_path),
        &revsets,
    ))
    .map_err(|err| ExportError::Command(format!("{err:?}")))?;
    export_records(&export).map_err(Into::into)
}

fn export_records(
    export: &jj_cli::export::ExportWorkspace,
) -> Result<Vec<ExportRecord>, ExportError> {
    let store = export.repo.store();
    let mut records = Vec::new();
    let mut seen_trees = HashSet::new();

    for commit_id in &export.commit_ids {
        let commit = store.get_commit(commit_id)?;
        if commit.has_conflict() {
            return Err(ExportError::ConflictedRoot {
                commit_id: commit_id.hex(),
            });
        }
        let commit_proto = export_proto::commit_to_proto(commit.store_commit());
        records.push(ExportRecord {
            kind: "commit".to_owned(),
            category: "backend".to_owned(),
            object_id: Some(Buffer::from(commit_id.to_bytes())),
            name: None,
            path: None,
            bytes: Buffer::from(commit_proto.encode_to_vec()),
        });

        let root_tree_id = commit
            .tree_ids()
            .as_resolved()
            .expect("conflicted root tree was checked");
        let root_tree =
            pollster::block_on(store.get_tree(RepoPath::root().to_owned(), root_tree_id))?;
        export_tree_records(&mut records, &mut seen_trees, root_tree)?;
    }

    export_ref_records(&mut records, export.repo.view());
    Ok(records)
}

fn export_tree_records(
    records: &mut Vec<ExportRecord>,
    seen_trees: &mut HashSet<TreeId>,
    tree: Tree,
) -> Result<(), ExportError> {
    if !seen_trees.insert(tree.id().clone()) {
        return Ok(());
    }
    let tree_proto = export_proto::tree_to_proto(tree.data());
    records.push(ExportRecord {
        kind: "tree".to_owned(),
        category: "backend".to_owned(),
        object_id: Some(Buffer::from(tree.id().to_bytes())),
        name: None,
        path: Some(tree.dir().as_internal_file_string().to_owned()),
        bytes: Buffer::from(tree_proto.encode_to_vec()),
    });

    for (path, value) in tree.entries_matching(&EverythingMatcher) {
        if let TreeValue::GitSubmodule(_) = value {
            return Err(ExportError::Submodule {
                tree_id: tree.id().hex(),
                path: path.as_internal_file_string().to_owned(),
            });
        }
    }
    for entry in tree.entries_non_recursive() {
        if let TreeValue::Tree(id) = entry.value() {
            let subtree =
                pollster::block_on(tree.store().get_tree(tree.dir().join(entry.name()), id))?;
            export_tree_records(records, seen_trees, subtree)?;
        }
    }
    Ok(())
}

fn export_ref_records(records: &mut Vec<ExportRecord>, view: &jj_lib::view::View) {
    for (name, target) in view.local_bookmarks() {
        let proto = export_proto::bookmark_to_proto(name.as_str(), target);
        records.push(ExportRecord {
            kind: "bookmark".to_owned(),
            category: "op_store".to_owned(),
            object_id: None,
            name: Some(name.as_str().to_owned()),
            path: None,
            bytes: Buffer::from(proto.encode_to_vec()),
        });
    }
    for (name, target) in view.local_tags() {
        let proto = export_proto::tag_to_proto(name.as_str(), target);
        records.push(ExportRecord {
            kind: "tag".to_owned(),
            category: "op_store".to_owned(),
            object_id: None,
            name: Some(name.as_str().to_owned()),
            path: None,
            bytes: Buffer::from(proto.encode_to_vec()),
        });
    }
    for (name, target) in view.git_refs() {
        let proto = export_proto::git_ref_to_proto(name.as_str(), target);
        records.push(ExportRecord {
            kind: "git_ref".to_owned(),
            category: "op_store".to_owned(),
            object_id: None,
            name: Some(name.as_str().to_owned()),
            path: None,
            bytes: Buffer::from(proto.encode_to_vec()),
        });
    }
    for (symbol, remote_ref) in view.all_remote_bookmarks() {
        let proto = export_proto::remote_ref_to_proto(symbol.name.as_str(), remote_ref);
        records.push(ExportRecord {
            kind: "remote_bookmark".to_owned(),
            category: "op_store".to_owned(),
            object_id: None,
            name: Some(symbol.to_string()),
            path: None,
            bytes: Buffer::from(proto.encode_to_vec()),
        });
    }
    for (symbol, remote_ref) in view.all_remote_tags() {
        let proto = export_proto::remote_ref_to_proto(symbol.name.as_str(), remote_ref);
        records.push(ExportRecord {
            kind: "remote_tag".to_owned(),
            category: "op_store".to_owned(),
            object_id: None,
            name: Some(symbol.to_string()),
            path: None,
            bytes: Buffer::from(proto.encode_to_vec()),
        });
    }
}
