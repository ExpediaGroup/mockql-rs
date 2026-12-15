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
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  let index = OnceCell::new();
  FuncRegistration::new("get_references")
    .in_global_namespace()
    .with_params_info(["name: String", "Map"])
    .with_comments([
      "/// Find direct, non-introspection coordinates referencing a named type. Results are grouped by .fields,",
      "/// .arguments (e.g. Owner.field(arg:)), .input_fields and .directive_arguments (including local directives).",
    ])
    .set_into_module(module, move |name: &str| {
      definition::get_references(index.get_or_init(|| definition::index(&schema)), name)
    });
}
