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

mod definition;

#[cfg(test)]
mod tests;

use super::get_references::ReferenceIndex;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use definition::{DEFAULT_LIMIT, KINDS, MAX_LIMIT};
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, index: Rc<ReferenceIndex>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("find_references")
    .in_global_namespace()
    .with_params_info(["name: String", "Map"])
    .with_comments([
      "/// Find direct, non-introspection references to a named type as a map with .total, .truncated and .items.",
      "/// Each Reference in .items is a direct reference sorted by coordinate, not a ranked search result; it exposes .coordinate, .kind, .signature and native .definition.",
    ])
    .set_into_module(module, {
      let schema = Rc::clone(&schema);
      let index = Rc::clone(&index);
      move |name: &str| definition::find_references(&schema, &index, name, Map::new())
    });
  FuncRegistration::new("find_references")
    .in_global_namespace()
    .with_params_info(["name: String", "options: Map", "Map"])
    .with_comments([
      format!(
        "/// Options: #{{kinds: [\"field\"], pattern: \"Query.\", limit: {DEFAULT_LIMIT}}}. Default limit {DEFAULT_LIMIT}, max {MAX_LIMIT}."
      ),
      format!(
        "/// kinds must be a nonempty subset of {}; pattern is a case-insensitive coordinate substring.",
        KINDS.join(", ")
      ),
      "/// Returns a map with .total, .truncated and .items; Reference entries are direct references sorted by coordinate exposing .coordinate, .kind, .signature and native .definition."
        .to_string(),
    ])
    .set_into_module(module, move |name: &str, options: Map| {
      definition::find_references(&schema, &index, name, options)
    });
}
