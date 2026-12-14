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

use rhai::{Dynamic, FuncRegistration, Module};

#[derive(Clone)]
pub(in crate::codemode::registrar) struct RootFields {
  pub query: Dynamic,
  pub mutation: Dynamic,
  pub subscription: Dynamic,
}

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<RootFields>("RootFields");
  FuncRegistration::new_index_getter()
    .with_params_info(["roots: RootFields", "kind: String", "[FieldDefinition]"])
    .set_into_module(
      module,
      |roots: &mut RootFields, kind: &str| -> Result<Dynamic, Box<rhai::EvalAltResult>> {
        match kind {
          "query" => Ok(roots.query.clone()),
          "mutation" => Ok(roots.mutation.clone()),
          "subscription" => Ok(roots.subscription.clone()),
          _ => Err(format!("Unknown root `{kind}`; use query, mutation or subscription").into()),
        }
      },
    );
  FuncRegistration::new_getter("query")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| roots.query.clone());
  FuncRegistration::new_getter("mutation")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| roots.mutation.clone());
  FuncRegistration::new_getter("subscription")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| roots.subscription.clone());
}
