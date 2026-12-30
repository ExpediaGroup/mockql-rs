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

pub(super) use definition::{Goal, Parents, predecessors};

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, implementers: Rc<super::ImplementerIndex>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("shortest_path")
    .in_global_namespace()
    .with_params_info(["from: String", "to: String", "[String]?"])
    .with_comments([
      "/// Find a path between type names with the fewest fields, then fewest ... on Type steps. Ignores arguments.",
      "/// Abstract targets allow overlapping types. Same type: []; unreachable: (); unknown type: error.",
    ])
    .set_into_module(module, move |from: &str, to: &str| {
      definition::shortest_path(&schema, &implementers, from, to)
    });
}
