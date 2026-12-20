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

use crate::codemode::registrar::types::TypeSummary;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, implementers: Rc<super::ImplementerIndex>) {
  let schema_default = Rc::clone(schema);
  let implementers_default = Rc::clone(&implementers);
  FuncRegistration::new("describe_type")
    .in_global_namespace()
    .with_params_info(["name: String", "Map"])
    .with_comments([
      "/// Compact schema type summary: common keys name, kind, total, truncated.",
      "/// total counts matching primary members before limit (fields for objects/interfaces, input_fields for inputs,",
      "/// values for enums, possible_types for unions; 0 for scalars). truncated is true when any list was cut by limit.",
      "/// Options: #{pattern: \"\", limit: 20, include_deprecated: false}; limit 1-50. Pattern matches field, input field",
      "/// and enum value names case-insensitively, not interfaces or possible_types (including unions).",
    ])
    .set_into_module(module, move |name: &str| {
      definition::describe_type(&schema_default, &implementers_default, name, Map::new()).map(TypeSummary::into_map)
    });
  let schema_options = Rc::clone(schema);
  let implementers_options = Rc::clone(&implementers);
  FuncRegistration::new("describe_type")
    .in_global_namespace()
    .with_params_info(["name: String", "options: Map", "Map"])
    .with_comments([
      "/// Same as describe_type(name) with an options map.",
      "/// Objects/interfaces have fields and interfaces; interfaces/unions have possible_types; input objects have",
      "/// input_fields, required_fields (filtered before its own limit) and is_one_of; enums have values; scalars only common keys.",
    ])
    .set_into_module(module, move |name: &str, options: Map| {
      definition::describe_type(&schema_options, &implementers_options, name, options).map(TypeSummary::into_map)
    });
}
