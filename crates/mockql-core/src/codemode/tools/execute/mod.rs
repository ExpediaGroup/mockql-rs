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

//! Engine setup, per-script resource limits, captured logs and JSON results.

mod logs;
#[cfg(test)]
mod tests;

use super::{Execution, MAX_ARRAY, MAX_MAP, MAX_OPERATIONS, MAX_STRING, ScriptContext};
use crate::codemode::registrar;
use apollo_compiler::ast::{DirectiveDefinition, EnumValueDefinition, FieldDefinition, InputValueDefinition, Type};
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
use apollo_compiler::{ExecutableDocument, Node, Schema};
use rhai::Dynamic;
use rhai::Engine;
use rhai::EvalAltResult;
use rhai::Scope;
use rhai::packages::{Package, StandardPackage};
use serde_json::Value;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Output of a single script, including any messages printed before an error.
pub struct ScriptOutput {
  /// The final expression as JSON or a script error.
  pub result: Result<Value, String>,
  /// Lines captured from `print`.
  pub logs: Vec<String>,
}

/// A reusable scripting environment for one validated schema.
pub struct ScriptRuntime {
  engine: Engine,
  context: Rc<ScriptContext>,
}

impl ScriptRuntime {
  /// Register the schema and helpers without enabling upstream requests.
  pub fn new(schema: Valid<Schema>) -> Self {
    Self::with_execution(schema, Execution::Offline)
  }

  /// Configure which validated operations may run through the host transport.
  pub fn with_execution(schema: Valid<Schema>, execution: Execution) -> Self {
    let mut engine = Engine::new_raw();
    engine
      .register_global_module(StandardPackage::new().as_shared_module())
      .disable_symbol("import")
      .disable_symbol("eval")
      .disable_symbol("curry")
      .set_max_operations(MAX_OPERATIONS)
      .set_max_expr_depths(64, 32)
      .set_max_variables(256)
      .set_max_array_size(MAX_ARRAY)
      .set_max_map_size(MAX_MAP)
      .set_max_string_size(MAX_STRING);
    let context = Rc::new(ScriptContext::new(execution));
    let clock = Rc::clone(&context);
    engine.on_progress(move |_| (Instant::now() >= clock.deadline.get()).then_some(Dynamic::UNIT));
    registrar::register(&mut engine, schema, Rc::clone(&context));
    Self { engine, context }
  }

  /// Evaluate a script with a fresh scope, log buffer and execution budget.
  pub fn execute(&mut self, code: &str) -> ScriptOutput {
    self.evaluate(code, &mut Scope::new())
  }

  /// Run the registered `slice_schema` with one or more questions bound as data.
  pub fn slice_schema(&mut self, queries: Vec<String>) -> ScriptOutput {
    let query: rhai::Array = queries.into_iter().map(Dynamic::from).collect();
    self.evaluate("slice_schema(query)", Scope::new().push_constant("query", query))
  }

  fn evaluate(&mut self, code: &str, scope: &mut Scope<'_>) -> ScriptOutput {
    let logs = logs::capture(&mut self.engine);
    self.context.deadline.set(Instant::now() + Duration::from_secs(5));
    let result = self
      .engine
      .eval_with_scope::<Dynamic>(scope, code)
      .and_then(|mut value| {
        // Native results are opaque to Rhai's size checks until expanded into maps.
        // Once over budget, stop expanding: the size check below rejects the whole output.
        let mut entries = 0;
        value.deep_scan(|item| {
          if entries <= MAX_MAP && let Some(map) = registrar::types::compact_projection(item) {
            entries += map.len();
            *item = Dynamic::from_map(map);
          }
        });
        if entries > 0 {
          self.engine.ensure_data_size_within_limits(&value)?;
        }
        Ok(value)
      })
      .map_err(|err| {
        let inner = err.unwrap_inner();
        let hint = match inner {
          EvalAltResult::ErrorFunctionNotFound(signature, _) => function_hint(signature).map(str::to_owned),
          EvalAltResult::ErrorDotExpr(message, _) => property_hint(message),
          EvalAltResult::ErrorParsing(..) if code.contains("inspect_schema(") => Some(
            r#"Return the inspect_schema map directly. To match output field names beyond its limit, try get_fields_by_pattern("User", ["name", "role"]).map(|f| f.signature)"#.into(),
          ),
          _ => None,
        };
        if let Some(hint) = hint {
          return format!("{err}\n{hint}");
        }
        match inner {
          EvalAltResult::ErrorStackOverflow(..) => format!(
            "{err}\nRhai call depth limit: {} (closures count). Use a loop with an array as a stack instead of recursion.",
            self.engine.max_call_levels()
          ),
          EvalAltResult::ErrorTooManyOperations(..) => format!(
            "{err}\nRhai operation limit: {}. Narrow the scan or split it across calls.", self.engine.max_operations()
          ),
          EvalAltResult::ErrorTerminated(..) => format!("{err}\nFive-second deadline exceeded. Narrow the scan or split it across calls."),
          EvalAltResult::ErrorDataTooLarge(..) => format!(
            "{err}\nLimits: {MAX_ARRAY} array items, {MAX_MAP} map entries, {MAX_STRING} string bytes. Filter or aggregate before collecting; page with .extract(offset, count)."
          ),
          _ => err.to_string(),
        }
      })
      .and_then(|value| rhai::serde::from_dynamic(&value).map_err(|_| return_hint(&value)));
    ScriptOutput {
      result,
      logs: logs.take(),
    }
  }
}

fn function_hint(signature: &str) -> Option<&'static str> {
  let (name, _) = signature.split_once(" (")?;
  match name {
    "validate" if signature == "validate (())" => Some(
      "validate expects a GraphQL string. Rhai replace changes a string in place. Use q.replace(old, new) then validate(q) without reassigning q.",
    ),
    "get_fields" => Some("Pass a type or its exact name: get_fields(\"User\").map(|f| f.signature)"),
    "get_input_types" => Some(
      "Pass a field, directive, argument or input field definition: get_input_types(resolve_schema_coordinate(\"Query.search\")).map(|t| t.name)",
    ),
    "get_implementations" => Some("Pass a type, not its name: get_implementations(get_type(\"Node\")).map(|t| t.name)"),
    "get_possible_types" => Some("Pass a type, not its name: get_possible_types(get_type(\"Node\")).map(|t| t.name)"),
    "get_values" => Some("Pass a type or its exact name: get_values(\"Status\").map(|v| v.value)"),
    "get_input_fields" => Some("Pass a type or its exact name: get_input_fields(\"Filter\").map(|f| f.signature)"),
    "get_enum_values" => {
      Some("get_enum_values is not registered; use get_values(get_type(\"Status\")).map(|v| v.value)")
    }
    "to_lowercase" | "toLowerCase" | "toLower" => Some(r#"Use "ABC".to_lower()"#),
    "startsWith" => Some(r#"Use "User.name".starts_with("User.")"#),
    "slice" => Some("For arrays use .extract(offset, count), e.g. hits.extract(0, 5)"),
    _ => None,
  }
}

fn property_hint(message: &str) -> Option<String> {
  let property = message.split("Unknown property '").nth(1)?.split('\'').next()?;
  let type_name = message.split("registered for type '").nth(1)?.split('\'').next()?;
  if type_name == "ExtendedType" {
    return match property {
      "enumValues" | "enum_values" | "values" => Some(
        "Use get_values(t) for an enum: get_values(get_type(\"Status\")).map(|v| v.value)".into(),
      ),
      "inputFields" | "input_fields" => Some(
        "Use get_input_fields(t) for an input object: get_input_fields(get_type(\"Filter\")).map(|f| f.signature)"
          .into(),
      ),
      "fields" => Some(
        "Use get_fields(t) for an object or interface: get_fields(get_type(\"User\")).map(|f| f.signature)"
          .into(),
      ),
      "definition" => Some(
        "get_type returns the ExtendedType itself; use t.sdl, get_fields(t), get_input_fields(t), get_values(t) or get_implementations(t)"
          .into(),
      ),
      "possibleTypes" | "possible_types" => Some(
        "Use get_implementations(t) or get_possible_types(t) for interfaces and unions: get_implementations(get_type(\"Node\")).map(|t| t.name)"
          .into(),
      ),
      "signature" => Some(
        "ExtendedType has no .signature; use t.sdl or map members to .signature: get_fields(get_type(\"User\")).map(|f| f.signature)"
          .into(),
      ),
      _ => None,
    };
  }
  match (type_name, property) {
    ("array", "length") => Some("Use .len() for the array length.".into()),
    ("array", "hits") => Some("Arrays have no .hits. If this came from search_schema: search_schema returns an array, so map it directly, e.g. hits.map(|h| h.coordinate).".into()),
    ("string", "name" | "signature") => Some(format!(
      "If you're reading .fields from inspect_schema or describe_type, each item is already a string containing the field signature. Try get_fields(\"User\").map(|f| f.{property})."
    )),
    ("SearchResult", "owner") => Some("Use hit.coordinate for the qualified name, e.g. User.email for a field.".into()),
    ("Type", _) => Some("Use t.named_type for the name, t.text for the full type, or t.is_list, t.is_non_null and t.type_kind for its shape.".into()),
    ("FieldDefinition", "definition") => {
      Some("FieldDefinition has no .definition; use f.signature, f.name or f.type.text".into())
    }
    (_, "definition") if type_name.ends_with("Definition") => Some(format!(
      "{type_name} has no .definition; use its own getters, e.g. .name, .signature or .text"
    )),
    _ => None,
  }
}

fn non_serializable_type(value: &Dynamic) -> Option<&'static str> {
  let kind = if value.is::<ExtendedType>() {
    Some("ExtendedType")
  } else if value.is::<Node<FieldDefinition>>() {
    Some("FieldDefinition")
  } else if value.is::<Node<InputValueDefinition>>() {
    Some("InputValueDefinition")
  } else if value.is::<Node<EnumValueDefinition>>() {
    Some("EnumValueDefinition")
  } else if value.is::<Node<DirectiveDefinition>>() {
    Some("DirectiveDefinition")
  } else if value.is::<Type>() {
    Some("Type")
  } else if value.is::<ExecutableDocument>() {
    Some("ExecutableDocument")
  } else {
    None
  };
  if kind.is_some() {
    return kind;
  }
  if let Ok(array) = value.as_array_ref() {
    return array.iter().find_map(non_serializable_type);
  }
  if let Ok(map) = value.as_map_ref() {
    return map.values().find_map(non_serializable_type);
  }
  None
}

fn return_hint(value: &Dynamic) -> String {
  match non_serializable_type(value) {
    Some("ExtendedType") => {
      "Return JSON-compatible values, not GraphQL nodes. For an ExtendedType use t.name, t.kind, t.sdl, get_fields(t).map(|f| f.signature), get_input_fields(t).map(|f| f.signature), get_values(t).map(|v| v.value) or get_implementations(t).map(|t| t.name).".into()
    }
    Some("FieldDefinition") => {
      "Return JSON-compatible values, not GraphQL nodes. For a FieldDefinition use f.signature or f.name, e.g. get_fields(get_type(\"User\")).map(|f| f.signature).".into()
    }
    Some("InputValueDefinition") => {
      "Return JSON-compatible values, not GraphQL nodes. For an InputValueDefinition use a.signature or a.name, e.g. get_input_fields(get_type(\"Filter\")).map(|f| f.signature).".into()
    }
    Some("EnumValueDefinition") => {
      "Return JSON-compatible values, not GraphQL nodes. For an EnumValueDefinition use v.value, e.g. get_values(get_type(\"Status\")).map(|v| v.value).".into()
    }
    Some("DirectiveDefinition") => {
      "Return JSON-compatible values, not GraphQL nodes. For a DirectiveDefinition use d.name, d.locations or d.arguments.map(|a| a.signature), e.g. get_directive_definitions_by_pattern(\"tag\").map(|d| d.name).".into()
    }
    Some("Type") => {
      "Return JSON-compatible values, not GraphQL nodes. For a Type use t.text, t.named_type or t.type_kind, e.g. get_fields(get_type(\"User\")).map(|f| f.type.text).".into()
    }
    Some("ExecutableDocument") => {
      "Return JSON-compatible values, not GraphQL nodes. Use print_ast(doc), visit(doc, #{}) or validate(source) instead of a raw document.".into()
    }
    _ => {
      "Return JSON-compatible values, not GraphQL nodes. Use .signature/.name/.coordinate/.text/.value, or print_ast/validate for documents.".into()
    }
  }
}
