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

pub(super) use definition::ReferenceIndex;

use super::ScriptResult;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, index: Rc<ReferenceIndex>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("get_references")
    .in_global_namespace()
    .with_params_info(["name: String", "Map"])
    .with_comments([
      "/// Find direct, non-introspection references to a named type. Returns arrays of coordinate strings grouped by",
      "/// .fields, .arguments (e.g. Owner.field(arg:)), .input_fields and .directive_arguments (including local directives).",
      "/// Resolve each string with resolve_schema_coordinate, or use find_references for sorted reference items with native definitions.",
    ])
    .set_into_module(module, move |name: &str| -> ScriptResult<Map> {
      let references = index.lookup(&schema, "get_references", name)?;
      Ok(references.to_map())
    });
}
