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
  let schema = Rc::clone(schema);
  let roots = definition::get_root_types(&schema);
  FuncRegistration::new("get_root_types")
    .in_global_namespace()
    .with_params_info(["Map"])
    .with_comments([
      "/// Map the operation kinds present in the schema to root type names, e.g. get_root_types().query.",
    ])
    .set_into_module(module, move || roots.clone());
  FuncRegistration::new("get_root_fields_by_pattern")
    .in_global_namespace()
    .with_params_info(["pattern: String", "RootFields"])
    .with_comments([
      "/// Match root fields by case-insensitive name. Group with roots.query or roots[\"query\"], likewise mutation and subscription.",
      "/// Example: get_root_fields_by_pattern(\"trip\").map(|f| #{operation: f.operation, coordinate: f.coordinate,",
      "///   field: f.signature, children: get_fields(f.type.named_type).extract(0, 5).map(|c| c.signature)})",
    ])
    .set_into_module(module, move |pattern: &str| {
      definition::get_root_fields_by_pattern(&schema, pattern)
    });
}
