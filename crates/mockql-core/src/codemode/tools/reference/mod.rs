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

use super::{Execution, MAX_ARRAY, MAX_MAP, MAX_OPERATIONS, MAX_STRING, ScriptContext};
use crate::codemode::registrar;
use rhai::Engine;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Metadata {
  functions: Vec<Function>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Function {
  name: String,
  signature: String,
  #[serde(default)]
  doc_comments: Vec<String>,
  #[serde(default)]
  params: Vec<Parameter>,
  return_type: Option<String>,
}

#[derive(Deserialize)]
struct Parameter {
  #[serde(rename = "type")]
  type_name: String,
}

/// Rhai API reference generated from the bindings without a user schema.
pub fn reference() -> String {
  static REFERENCE: LazyLock<String> =
    LazyLock::new(|| build_reference().unwrap_or_else(|err| format!("Could not read Rhai metadata: {err}")));
  REFERENCE.clone()
}

fn build_reference() -> Result<String, Box<dyn std::error::Error>> {
  // The bindings capture a schema but never run while Rhai enumerates their metadata.
  let schema = crate::to_schema_with_mock_directive("type Query { placeholder: Boolean }")?;
  let mut engine = Engine::new_raw();
  registrar::register(&mut engine, schema, Rc::new(ScriptContext::new(Execution::Offline)));
  let mut metadata: Metadata = serde_json::from_str(&engine.gen_fn_metadata_to_json(false)?)?;
  metadata.functions.sort_by(|a, b| a.signature.cmp(&b.signature));

  let mut text = format!(
    r#"Rhai API:
  Return plain data, not nodes. Quote reserved map keys: #{{name: a.name, "default": a.default_value?.text}}.
  Use .extract(0, 5) to slice arrays. print() goes to logs. Each script has a fresh scope.
  Avoid reserved names (use, is, call, default, _). Define helpers with fn or invoke closures via .call(...).
  fn arguments are copies (no .clone()); return changed arrays/maps. Don't capture the receiver in its own filter.
  Call depth limit: {} (closures count). Use a loop and array stack for traversal. Seed .reduce(|acc, x| ..., initial).
  Limits: {MAX_OPERATIONS} operations, 5s, {MAX_ARRAY} array items, {MAX_MAP} map entries, {MAX_STRING} string bytes. Filter before collecting.
  .sort() and .replace() mutate in place; like try/catch they return (). Return the changed variable afterwards.
  Patterns are case-insensitive substrings; "" matches all. Exact names are case-sensitive.
  Missing exact names throw by default. inspect_schema returns an error for each missing key.
  .signature includes types, arguments and defaults. Check .deprecation_reason and input type .is_one_of separately.

Functions:
"#,
    engine.max_call_levels(),
  );
  let mut types = BTreeMap::<String, String>::new();
  for function in metadata.functions {
    if let Some(property) = function.name.strip_prefix("get$") {
      if let ([receiver], Some(return_type)) = (function.params.as_slice(), function.return_type) {
        types
          .entry(receiver.type_name.clone())
          .or_default()
          .push_str(&format!(" {property}: {return_type},"));
      }
    } else if !function.name.starts_with("index$get$") {
      text.push_str(&format!("  {}\n", function.signature));
      for line in function.doc_comments {
        let line = line.strip_prefix("/// ").unwrap_or(&line);
        text.push_str(&format!("    {line}\n"));
      }
    }
  }
  text.push_str("\nRead-only properties (? means absent = (); kind values are lowercase strings):\n");
  for (name, properties) in types {
    text.push_str(&format!("  {name} {{{properties} }}\n"));
  }
  Ok(text)
}

#[test]
fn reference_lists_exactly_the_registered_functions() {
  let schema = crate::to_schema_with_mock_directive(include_str!("../../../graphql/schema.graphql")).unwrap();
  let mut engine = Engine::new_raw();
  registrar::register(&mut engine, schema, Rc::new(ScriptContext::new(Execution::Offline)));
  let metadata: Metadata = serde_json::from_str(&engine.gen_fn_metadata_to_json(false).unwrap()).unwrap();
  let mut registered: Vec<_> = metadata
    .functions
    .into_iter()
    .filter(|f| !f.name.starts_with("get$") && !f.name.starts_with("index$get$"))
    .map(|f| f.signature)
    .collect();
  registered.sort_unstable();
  let text = reference();
  assert!(text.contains("inspect_schema(names: [String]) -> Map"));
  assert!(text.contains("get_field(owner: String, name: String) -> FieldDefinition"));
  assert!(text.contains("inspect_schema returns an error for each missing key"));
  let documented: Vec<_> = text
    .lines()
    .filter_map(|line| line.strip_prefix("  "))
    .filter(|line| !line.starts_with(' ') && line.contains(") -> "))
    .collect();
  assert_eq!(registered, documented);
}
