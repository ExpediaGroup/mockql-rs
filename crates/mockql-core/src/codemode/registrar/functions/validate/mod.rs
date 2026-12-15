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

pub(super) use definition::{checked_document, validate as document};

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Array, FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("validate")
    .in_global_namespace()
    .with_params_info(["source: String", "[String]"])
    .with_comments([
      "/// Check a GraphQL document locally without runtime values. Returns compact diagnostics or [] if valid.",
    ])
    .set_into_module(module, move |source: &str| diagnostics(document(&schema, source)));
}

pub(super) fn diagnostics<T>(result: Result<T, Vec<String>>) -> Array {
  match result {
    Ok(_) => Vec::new(),
    Err(messages) => messages.into_iter().map(Into::into).collect(),
  }
}
