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

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
pub(super) use definition::resolve;
use rhai::{Array, FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, implementers: Rc<super::ImplementerIndex>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("follow_fields")
    .in_global_namespace()
    .with_params_info(["from: String", "steps: [String]", "Map"])
    .with_comments([
      "/// Follow a type and field/`... on Type` steps (at most 16) compatible with shortest_path into a field path map.",
      "/// Returns from, to, depth (fields only), steps and required_arguments. Field steps: coordinate, name, signature, type, named_type;",
      "/// type condition steps: type_condition; required_arguments: coordinate, type. Throws on unknown types, aliases or impossible refinements.",
    ])
    .set_into_module(module, move |from: &str, steps: Array| {
      definition::follow_fields(&schema, &implementers, from, steps)
    });
}
