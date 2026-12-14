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

use apollo_compiler::ast::Type;
use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Type>("Type");
  FuncRegistration::new_getter("text")
    .with_params_info(["t: Type", "String"])
    .set_into_module(module, |t: &mut Type| t.to_string());
  FuncRegistration::new_getter("named_type")
    .with_params_info(["t: Type", "String"])
    .set_into_module(module, |t: &mut Type| t.inner_named_type().to_string());
  FuncRegistration::new_getter("is_list")
    .with_params_info(["t: Type", "bool"])
    .set_into_module(module, |t: &mut Type| t.is_list());
  FuncRegistration::new_getter("is_non_null")
    .with_params_info(["t: Type", "bool"])
    .set_into_module(module, |t: &mut Type| t.is_non_null());
  FuncRegistration::new_getter("type_kind")
    .with_params_info(["t: Type", "named|non_null_named|list|non_null_list"])
    .set_into_module(module, |t: &mut Type| match t {
      Type::Named(_) => "named",
      Type::NonNullNamed(_) => "non_null_named",
      Type::List(_) => "list",
      Type::NonNullList(_) => "non_null_list",
    });
}
