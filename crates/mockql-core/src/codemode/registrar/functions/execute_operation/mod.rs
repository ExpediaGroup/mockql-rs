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

use crate::codemode::tools::ScriptContext;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Map, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, context: Rc<ScriptContext>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("execute_operation")
    .in_global_namespace()
    .with_purity(false)
    .with_volatility(true)
    .with_params_info(["request: Map", "Map"])
    .with_comments([
      "/// Validate the same request map as validate_request, enforce permissions, then send to the configured endpoint.",
      "/// Returns data, errors and extensions when present. Mutations require explicit permission. No subscriptions.",
    ])
    .set_into_module(module, move |request: Map| {
      definition::execute_operation(&schema, &context, request)
    });
}
