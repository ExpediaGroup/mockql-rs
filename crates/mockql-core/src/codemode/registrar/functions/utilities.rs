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

use apollo_compiler::schema::ExtendedType;
use rhai::{FuncRegistration, Module};

// GraphQL names are ASCII. Match across camelCase fields and PascalCase types.
pub(super) fn matches_pattern(name: &str, pattern: &str) -> bool {
  pattern.is_empty()
    || name
      .as_bytes()
      .windows(pattern.len())
      .any(|part| part.eq_ignore_ascii_case(pattern.as_bytes()))
}

pub(super) fn register(module: &mut Module) {
  FuncRegistration::new("is_interface")
    .in_global_namespace()
    .with_comments(["/// True for a GraphQL interface."])
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| t.is_interface());
  FuncRegistration::new("is_union")
    .in_global_namespace()
    .with_comments(["/// True for a union of object types."])
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| t.is_union());
  FuncRegistration::new("is_input_object")
    .in_global_namespace()
    .with_comments(["/// True for an input object. Use get_input_fields(t) to inspect its fields."])
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| t.is_input_object());
  FuncRegistration::new("is_leaf")
    .in_global_namespace()
    .with_comments(["/// True for a scalar or enum, which cannot have a subselection."])
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| t.is_leaf());
  FuncRegistration::new("is_abstract")
    .in_global_namespace()
    .with_comments(["/// True for an interface or union. Use get_implementations(t) to list possible object types."])
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| t.is_union() || t.is_interface());
}
