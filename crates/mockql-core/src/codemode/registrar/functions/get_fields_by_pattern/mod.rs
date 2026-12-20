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

use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
use rhai::{Array, FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  FuncRegistration::new("get_fields_by_pattern")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "pattern: String", "[FieldDefinition]"])
    .with_comments([
      "/// Match fields of an object or interface by case-insensitive ASCII substring, otherwise [].",
      "/// Example: get_fields_by_pattern(get_type(\"User\"), \"name\").map(|f| f.signature)",
    ])
    .set_into_module(module, |ty: &mut ExtendedType, pattern: &str| {
      definition::by_pattern(ty, pattern)
    });
  FuncRegistration::new("get_fields_by_pattern")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "patterns: [String]", "[FieldDefinition]"])
    .with_comments([
      "/// Match fields containing any of 1-50 case-insensitive ASCII substring patterns, otherwise [].",
      "/// Preserves declaration order without duplicates.",
    ])
    .set_into_module(module, |ty: &mut ExtendedType, patterns: Array| {
      definition::by_patterns(ty, patterns)
    });
  let pattern_schema = Rc::clone(schema);
  FuncRegistration::new("get_fields_by_pattern")
    .in_global_namespace()
    .with_params_info(["name: String", "pattern: String", "[FieldDefinition]"])
    .with_comments(["/// Same as get_fields_by_pattern(get_type(name), pattern). Throws for unknown types."])
    .set_into_module(module, move |name: &str, pattern: &str| {
      definition::by_name(&pattern_schema, name, pattern)
    });
  let patterns_schema = Rc::clone(schema);
  FuncRegistration::new("get_fields_by_pattern")
    .in_global_namespace()
    .with_params_info(["name: String", "patterns: [String]", "[FieldDefinition]"])
    .with_comments([
      "/// Same as get_fields_by_pattern(get_type(name), patterns), with 1-50 string patterns.",
      "/// Throws for unknown types or bad pattern arrays.",
    ])
    .set_into_module(module, move |name: &str, patterns: Array| {
      definition::by_name_patterns(&patterns_schema, name, patterns)
    });
}
