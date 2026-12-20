// Copyright 2026 Expedia, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Custom Rhai views (`RootFields`, `SearchResult`, `Reference`) and JSON-ready maps (`FieldPath`, `TypeSummary`) that
//! group schema definitions or pair them with search evidence. Before JSON serialization,
//! `ScriptRuntime::execute` replaces each search result or reference projection with its compact view.

mod field_path;
mod root_fields;
mod search_result;
mod type_summary;

pub(in crate::codemode::registrar) use field_path::{FieldPath, PathStep};
use rhai::Module;
pub(in crate::codemode::registrar) use root_fields::RootFields;
pub(in crate::codemode) use search_result::compact_projection;
pub(in crate::codemode::registrar) use search_result::{REFERENCE_KINDS, Reference, SearchResult};
pub(in crate::codemode::registrar) use type_summary::TypeSummary;

pub(super) fn register(module: &mut Module) {
  root_fields::register(module);
  search_result::register(module);
}
