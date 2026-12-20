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

use super::super::getters;
use apollo_compiler::ast::Type;
use rhai::Module;

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Type>("Type");
  for getter in getters("text", "signature", ["t: Type", "String"]) {
    getter.set_into_module(module, |t: &mut Type| t.to_string());
  }
  for getter in getters("named_type", "namedType", ["t: Type", "String"]) {
    getter.set_into_module(module, |t: &mut Type| t.inner_named_type().to_string());
  }
  for getter in getters("is_list", "isList", ["t: Type", "bool"]) {
    getter.set_into_module(module, |t: &mut Type| t.is_list());
  }
  for getter in getters("is_non_null", "isNonNull", ["t: Type", "bool"]) {
    getter.set_into_module(module, |t: &mut Type| t.is_non_null());
  }
  for getter in getters(
    "type_kind",
    "typeKind",
    ["t: Type", "named|non_null_named|list|non_null_list"],
  ) {
    getter.set_into_module(module, |t: &mut Type| match t {
      Type::Named(_) => "named",
      Type::NonNullNamed(_) => "non_null_named",
      Type::List(_) => "list",
      Type::NonNullList(_) => "non_null_list",
    });
  }
}
