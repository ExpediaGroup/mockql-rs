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
mod variables;

use super::validate::diagnostics;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
pub(super) use definition::{ValidatedRequest, validate_request};
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("validate_request")
    .in_global_namespace()
    .with_params_info(["request: Map", "[String]"])
    .with_comments([
      "/// Check the document, operation selection and variables locally. Returns diagnostics or [] if valid.",
      "/// Request: #{query: source, variables: #{id: \"1\"}, operationName: \"Film\"}. Omitted variables default to an empty map.",
      "/// Supply operationName for multiple operations. Queries and mutations only; no permission or server-specific scalar checks.",
    ])
    .set_into_module(module, move |request: Map| {
      diagnostics(validate_request(&schema, request))
    });
}
