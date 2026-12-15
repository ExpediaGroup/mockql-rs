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

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let all = Rc::clone(schema);
  FuncRegistration::new("get_types")
    .in_global_namespace()
    .with_params_info(["[ExtendedType]"])
    .with_comments([
      "/// List all types including scalars but excluding __ introspection types.",
      "/// Built-in scalar descriptions (ID, String, Int, Float, Boolean) come from Apollo, not the upstream server.",
    ])
    .set_into_module(module, move || definition::get_types(&all));
  let schema = Rc::clone(schema);
  FuncRegistration::new("get_types_by_pattern")
    .in_global_namespace()
    .with_params_info(["pattern: String", "[ExtendedType]"])
    .with_comments(["/// Match types by name, including __ introspection types. Example: get_types_by_pattern(\"user\").map(|t| t.name)"])
    .set_into_module(module, move |pattern: &str| {
      definition::get_types_by_pattern(&schema, pattern)
    });
}
