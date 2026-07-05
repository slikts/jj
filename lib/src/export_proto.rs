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

use crate::backend::Commit;
use crate::backend::CommitId;
use crate::backend::Tree;
use crate::object_id::ObjectId as _;
use crate::op_store::RefTarget;
use crate::op_store::RemoteRef;
use crate::protos::simple_op_store;
use crate::protos::simple_store;

pub fn commit_to_proto(commit: &Commit) -> simple_store::Commit {
    crate::simple_backend::commit_to_proto(commit)
}

pub fn tree_to_proto(tree: &Tree) -> simple_store::Tree {
    crate::simple_backend::tree_to_proto(tree)
}

pub fn ref_target_to_proto(target: &RefTarget) -> Option<simple_op_store::RefTarget> {
    let term_to_proto = |term: &Option<CommitId>| simple_op_store::ref_conflict::Term {
        value: term.as_ref().map(|id| id.to_bytes()),
    };
    let merge = target.as_merge();
    let conflict_proto = simple_op_store::RefConflict {
        removes: merge.removes().map(term_to_proto).collect(),
        adds: merge.adds().map(term_to_proto).collect(),
    };
    Some(simple_op_store::RefTarget {
        value: Some(simple_op_store::ref_target::Value::Conflict(conflict_proto)),
    })
}

pub fn ref_target_to_terms_proto(target: &RefTarget) -> Vec<simple_op_store::RefTargetTerm> {
    target
        .as_merge()
        .iter()
        .map(|term| term.as_ref().map(|id| id.to_bytes()))
        .map(|value| simple_op_store::RefTargetTerm { value })
        .collect()
}

pub fn bookmark_to_proto(name: &str, target: &RefTarget) -> simple_op_store::Bookmark {
    #[expect(deprecated)]
    simple_op_store::Bookmark {
        name: name.to_owned(),
        local_target: ref_target_to_proto(target),
        remote_bookmarks: Vec::new(),
    }
}

pub fn tag_to_proto(name: &str, target: &RefTarget) -> simple_op_store::Tag {
    simple_op_store::Tag {
        name: name.to_owned(),
        target: ref_target_to_proto(target),
    }
}

pub fn git_ref_to_proto(name: &str, target: &RefTarget) -> simple_op_store::GitRef {
    #[expect(deprecated)]
    simple_op_store::GitRef {
        name: name.to_owned(),
        commit_id: Vec::new(),
        target: ref_target_to_proto(target),
    }
}

pub fn remote_ref_to_proto(name: &str, remote_ref: &RemoteRef) -> simple_op_store::RemoteRef {
    simple_op_store::RemoteRef {
        name: name.to_owned(),
        target_terms: ref_target_to_terms_proto(&remote_ref.target),
        state: remote_ref_state_to_proto(remote_ref.state),
    }
}

pub fn remote_ref_state_to_proto(state: crate::op_store::RemoteRefState) -> i32 {
    match state {
        crate::op_store::RemoteRefState::New => simple_op_store::RemoteRefState::New.into(),
        crate::op_store::RemoteRefState::Tracked => simple_op_store::RemoteRefState::Tracked.into(),
    }
}
