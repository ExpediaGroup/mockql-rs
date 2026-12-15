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

//! Runtime variable coercion and nested @oneOf checks.

use apollo_compiler::Schema;
use apollo_compiler::ast::Type;
use apollo_compiler::executable::Operation;
use apollo_compiler::request::coerce_variable_values;
use apollo_compiler::response::{JsonMap, JsonValue};
use apollo_compiler::validation::Valid;

pub(super) fn check_variables(schema: &Valid<Schema>, op: &Operation, variables: &JsonMap) -> Result<(), String> {
  let coerced = coerce_variable_values(schema, op, variables).map_err(|err| err.message().to_string())?;
  // Apollo 1.32 coerces input objects but doesn't enforce @oneOf.
  if schema.directive_definitions.contains_key("oneOf") {
    for var in &op.variables {
      if let Some(value) = coerced.get(var.name.as_str()) {
        check_one_of(schema, &var.ty, value).map_err(|err| format!("Variable ${}: {err}", var.name))?;
      }
    }
  }
  Ok(())
}

fn check_one_of(schema: &Schema, ty: &Type, value: &JsonValue) -> Result<(), String> {
  if let Some(items) = value.as_array()
    && ty.is_list()
  {
    for item in items {
      check_one_of(schema, ty.item_type(), item)?;
    }
  } else if let Some(fields) = value.as_object()
    && let Some(input) = schema.get_input_object(ty.inner_named_type())
  {
    if input.directives.has("oneOf") && (fields.len() != 1 || fields.values().any(JsonValue::is_null)) {
      return Err(format!("{} @oneOf requires exactly one non-null field", input.name));
    }
    for (name, child) in fields {
      if let Some(field) = input.fields.get(name.as_str()) {
        check_one_of(schema, &field.ty, child)?;
      }
    }
  }
  Ok(())
}
