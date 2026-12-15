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
  FuncRegistration::new("get_directive_definitions_by_pattern")
    .in_global_namespace()
    .with_params_info(["pattern: String", "[DirectiveDefinition]"])
    .with_comments([
      "/// Find directive definitions by name. URL introspection omits custom directive applications.",
      "/// .is_builtin means standard GraphQL (including oneOf); built-in signatures may be normalized.",
      "/// .is_injected means supplied by MockQL, e.g. @mock when absent.",
    ])
    .set_into_module(module, move |pattern: &str| {
      definition::get_directive_definitions_by_pattern(&schema, pattern)
    });
}
