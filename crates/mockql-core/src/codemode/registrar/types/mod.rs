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

//! Read-only getters shared by the sandbox and the schema-independent reference.

mod executable;
mod projections;
pub(super) mod schema;
mod shared;

pub(super) use executable::Selected;
pub(in crate::codemode) use projections::compact_projection;
pub(super) use projections::{FieldPath, PathStep, REFERENCE_KINDS, Reference, RootFields, SearchResult, TypeSummary};
use rhai::{Dynamic, FuncRegistration, Module};
pub(super) use schema::{native_definition, type_kind};

pub(in crate::codemode) fn module() -> Module {
  let mut module = Module::new();
  projections::register(&mut module);
  schema::register(&mut module);
  shared::register(&mut module);
  executable::register(&mut module);
  module
}

fn optional(text: Option<&impl ToString>) -> Dynamic {
  text.map_or(Dynamic::UNIT, |s| s.to_string().into())
}

// Only the canonical getter has parameter metadata, so aliases stay out of the MCP reference.
fn getters(name: &str, alias: &str, info: [&str; 2]) -> [FuncRegistration; 2] {
  [
    FuncRegistration::new_getter(name).with_params_info(info),
    FuncRegistration::new_getter(alias),
  ]
}
