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

//! Register both `slice_schema` overloads against the shared search index.
//! `definition` connects request validation, ranked search, root traversal and SDL rendering.

mod definition;
mod graph;
mod render;
mod request;
#[cfg(test)]
mod tests;

use super::search_schema::SharedIndex;
use crate::codemode::registrar::MAX_PHRASE_BYTES;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use request::{DEFAULT_MAX_BYTES, MAX_BYTES, MAX_INTENTS};
use rhai::{Dynamic, FuncRegistration, Map, Module};
use std::rc::Rc;

/// An output field as `(owner type, field name)`.
type Coord<'s> = (&'s str, &'s str);

pub(super) fn register(
  module: &mut Module,
  schema: &Rc<Valid<Schema>>,
  index: SharedIndex,
  implementers: Rc<super::ImplementerIndex>,
) {
  let schema = Rc::clone(schema);
  let slice = Rc::new(move |intent: Dynamic, options: Map| {
    definition::slice_schema(&schema, &index, &implementers, intent, options)
  });
  let plain = Rc::clone(&slice);
  FuncRegistration::new("slice_schema")
    .in_global_namespace()
    .with_params_info(["intent: String | [String]", "String"])
    .with_comments([
      &format!(
        "/// Compact SDL excerpt for 1–{MAX_INTENTS} nonblank intents (each ≤{MAX_PHRASE_BYTES} UTF-8 bytes): ranked fields, their root paths and nearby fields."
      ),
      "/// Interleaves ranked hits round robin. Returns \"\" when no reachable match fits.",
      "/// An excerpt, not a schema: it may hold bare type stubs and partial interfaces. Validate operations against the full schema.",
    ])
    .set_into_module(module, move |intent: Dynamic| plain(intent, Map::new()));
  FuncRegistration::new("slice_schema")
    .in_global_namespace()
    .with_params_info(["intent: String | [String]", "options: Map", "String"])
    .with_comments([
      &format!("/// Options: #{{max_bytes: {DEFAULT_MAX_BYTES}, operation: \"query\"}}."),
      &format!(
        "/// max_bytes 1–{MAX_BYTES} caps the UTF-8 length; operation is query, mutation or subscription and must have a root type."
      ),
    ])
    .set_into_module(module, move |intent: Dynamic, options: Map| slice(intent, options));
}
