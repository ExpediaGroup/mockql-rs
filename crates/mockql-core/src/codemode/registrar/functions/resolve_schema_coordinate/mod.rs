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

pub(super) use definition::lookup;

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("resolve_schema_coordinate")
    .in_global_namespace()
    .with_params_info(["coordinate: String", "Dynamic"])
    .with_comments([
      "/// Resolve an exact schema coordinate to its native definition. Accepts coordinates from get_references:",
      "/// Type, Type.field, Type.field(arg:), Input.field, Enum.VALUE, @directive or @directive(arg:).",
    ])
    .set_into_module(module, move |coordinate: &str| {
      definition::resolve_schema_coordinate(&schema, coordinate)
    });
}
