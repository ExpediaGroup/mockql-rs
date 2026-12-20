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
mod request;
#[cfg(test)]
mod tests;

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, implementers: Rc<super::ImplementerIndex>) {
  let schema = Rc::clone(schema);
  let find = Rc::new(move |from: &str, to: &str, options: Map| {
    definition::find_paths(&schema, &implementers, from, to, options)
  });
  let plain = Rc::clone(&find);
  FuncRegistration::new("find_paths")
    .in_global_namespace()
    .with_params_info(["from: String", "to: String", "[Map]"])
    .with_comments([
      "/// Find up to `limit` simple field paths to `to`, a named output type or exact `Type.field` coordinate.",
      "/// Paths are ordered by fewest total steps (fields and type conditions), then fewer type conditions, then step order.",
      "/// Each result has the follow_fields keys: from, to, depth, steps, required_arguments. Same type: empty path; unreachable: [].",
    ])
    .set_into_module(module, move |from: &str, to: &str| plain(from, to, Map::new()));
  FuncRegistration::new("find_paths")
    .in_global_namespace()
    .with_params_info(["from: String", "to: String", "options: Map", "[Map]"])
    .with_comments([
      "/// Options: #{limit: 3, max_depth: 4, avoid_fields: [\"Type.field\"]}.",
      "/// limit 1–10; max_depth 1–6 counts fields only, not type conditions; avoid_fields accepts up to 64 exact output field coordinates.",
      "/// Exhausting the search budget raises an error instead of returning partial field paths.",
    ])
    .set_into_module(module, move |from: &str, to: &str, options: Map| find(from, to, options));
}
