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

use super::super::{ScriptResult, visit};
use crate::codemode::execute::MAX_STRING;
use apollo_compiler::{ExecutableDocument, Name};
use regex::Regex;
use rhai::{Dynamic, ImmutableString, Map};
use std::sync::LazyLock;

const TYPES: &[&str] = &["NamedType", "ListType", "NonNullType"];
const VALUES: &[&str] = &[
  "Variable",
  "IntValue",
  "FloatValue",
  "StringValue",
  "BooleanValue",
  "NullValue",
  "EnumValue",
  "ObjectValue",
  "ListValue",
];

pub(super) fn print_ast(node: &mut Dynamic) -> ScriptResult<String> {
  let document = node.read_lock::<ExecutableDocument>().map(|doc| visit::document(&doc));
  let node = document.as_ref().unwrap_or(node);
  render(node, &[], 0).map_err(|err| format!("print_ast: {err}").into())
}

fn string(map: &Map, key: &str) -> Result<ImmutableString, String> {
  map
    .get(key)
    .and_then(|v| v.read_lock::<ImmutableString>())
    .map(|s| s.clone())
    .ok_or_else(|| format!("expected a string in `{key}`"))
}

// Edits are plain Rhai maps. Reject malformed slots rather than turning them into different GraphQL.
fn render(node: &Dynamic, allowed: &[&str], depth: usize) -> Result<String, String> {
  if depth > 128 {
    return Err("AST exceeds 128 levels".into());
  }
  let map = node
    .as_map_ref()
    .map_err(|_| "expected a parsed document or an AST map from visit()")?;
  let kind = string(&map, "kind")?;
  if !allowed.is_empty() && !allowed.contains(&kind.as_str()) {
    return Err(format!("expected {}, got {kind}", allowed.join(" or ")));
  }
  let get = |key: &str| map.get(key).filter(|v| !v.is_unit());
  let required = |key: &str| get(key).ok_or_else(|| format!("missing {kind}.{key}"));
  let child = |key: &str, kinds: &[&str]| render(required(key)?, kinds, depth + 1);
  let list = |key: &str, kinds: &[&str], separator: &str| -> Result<String, String> {
    let Some(items) = get(key) else {
      return Ok(String::new());
    };
    let items = items
      .as_array_ref()
      .map_err(|_| format!("expected an array in {kind}.{key}"))?;
    let mut text = String::new();
    for item in items.iter() {
      if !text.is_empty() {
        text.push_str(separator);
      }
      text.push_str(&render(item, kinds, depth + 1)?);
      if text.len() > MAX_STRING {
        return Err("output exceeds the Rhai string limit".into());
      }
    }
    Ok(text)
  };
  let name = || child("name", &["Name"]);
  let fragment_name = || {
    let n = name()?;
    if n == "on" {
      Err("invalid fragment name `on`".to_string())
    } else {
      Ok(n)
    }
  };
  let args = || list("arguments", &["Argument"], ", ").map(|s| wrap("(", s, ")"));
  let directives = || list("directives", &["Directive"], " ").map(|s| wrap(" ", s, ""));
  let selection = || child("selectionSet", &["SelectionSet"]);
  let text = match kind.as_str() {
    "Document" => list("definitions", &["OperationDefinition", "FragmentDefinition"], "\n\n")?,
    "OperationDefinition" => {
      let op = string(&map, "operation")?;
      if !matches!(op.as_str(), "query" | "mutation" | "subscription") {
        return Err(format!("invalid operation `{op}`"));
      }
      let name = if get("name").is_some() {
        format!(" {}", name()?)
      } else {
        String::new()
      };
      let vars = wrap("(", list("variableDefinitions", &["VariableDefinition"], ", ")?, ")");
      let dirs = directives()?;
      if op == "query" && name.is_empty() && vars.is_empty() && dirs.is_empty() {
        selection()?
      } else {
        format!("{op}{name}{vars}{dirs} {}", selection()?)
      }
    }
    "FragmentDefinition" => format!(
      "fragment {} on {}{} {}",
      fragment_name()?,
      child("typeCondition", &["NamedType"])?,
      directives()?,
      selection()?
    ),
    "VariableDefinition" => {
      let mut text = format!("{}: {}", child("variable", &["Variable"])?, child("type", TYPES)?);
      if get("defaultValue").is_some() {
        text.push_str(" = ");
        text.push_str(&child("defaultValue", VALUES)?);
      }
      text.push_str(&directives()?);
      text
    }
    "SelectionSet" => {
      let fields = list("selections", &["Field", "FragmentSpread", "InlineFragment"], "\n")?;
      if fields.is_empty() {
        return Err("empty selection set; remove its parent or select a field".into());
      }
      format!("{{\n  {}\n}}", fields.replace('\n', "\n  "))
    }
    "Field" => {
      let alias = if get("alias").is_some() {
        format!("{}: ", child("alias", &["Name"])?)
      } else {
        String::new()
      };
      let mut text = format!("{alias}{}{}{}", name()?, args()?, directives()?);
      if get("selectionSet").is_some() {
        text.push(' ');
        text.push_str(&selection()?);
      }
      text
    }
    "FragmentSpread" => format!("...{}{}", fragment_name()?, directives()?),
    "InlineFragment" => {
      let on = if get("typeCondition").is_some() {
        format!(" on {}", child("typeCondition", &["NamedType"])?)
      } else {
        String::new()
      };
      format!("...{on}{} {}", directives()?, selection()?)
    }
    "Argument" | "ObjectField" => format!("{}: {}", name()?, child("value", VALUES)?),
    "Directive" => format!("@{}{}", name()?, args()?),
    "Variable" => format!("${}", name()?),
    "NamedType" => name()?,
    "ListType" => format!("[{}]", child("type", TYPES)?),
    "NonNullType" => format!("{}!", child("type", &["NamedType", "ListType"])?),
    "ObjectValue" => {
      required("fields")?;
      format!("{{{}}}", list("fields", &["ObjectField"], ", ")?)
    }
    "ListValue" => {
      required("values")?;
      format!("[{}]", list("values", VALUES, ", ")?)
    }
    "NullValue" => "null".into(),
    "BooleanValue" => required("value")?
      .as_bool()
      .map_err(|_| "expected BooleanValue.value to be a boolean")?
      .to_string(),
    "StringValue" => {
      let block = get("block")
        .map(|v| v.as_bool().map_err(|_| "expected StringValue.block to be a boolean"))
        .transpose()?
        .unwrap_or(false);
      print_string(&string(&map, "value")?, block)
    }
    "Name" | "EnumValue" => {
      let v = string(&map, "value")?;
      if !Name::is_valid_syntax(&v) || (kind == "EnumValue" && matches!(v.as_str(), "null" | "true" | "false")) {
        return Err(format!("invalid {kind} `{v}`"));
      }
      v.to_string()
    }
    "IntValue" | "FloatValue" => {
      static NUMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$").unwrap());
      let v = string(&map, "value")?;
      if !NUMBER.is_match(&v) || v.contains(['.', 'e', 'E']) != (kind == "FloatValue") {
        return Err(format!("invalid {kind} `{v}`"));
      }
      v.to_string()
    }
    _ => return Err(format!("unsupported executable AST kind `{kind}`")),
  };
  if text.is_empty() {
    return Err(format!("empty {kind}"));
  }
  if text.len() > MAX_STRING {
    return Err("output exceeds the Rhai string limit".into());
  }
  Ok(text)
}

fn print_string(value: &str, block: bool) -> String {
  if block {
    // Apollo handles multiline indentation. A single-line block must not lose leading spaces.
    if value.contains('\n') {
      return apollo_compiler::ast::Value::String(value.to_owned())
        .serialize()
        .to_string();
    }
    if !value.contains('\r') && (value.is_empty() || !value.trim_matches([' ', '\t']).is_empty()) {
      let suffix = if value.ends_with(['"', '\\']) { "\n" } else { "" };
      return format!("\"\"\"{}{suffix}\"\"\"", value.replace("\"\"\"", "\\\"\"\""));
    }
  }
  let quoted = serde_json::Value::String(value.to_owned()).to_string();
  if !quoted.contains(char::is_control) {
    return quoted;
  }
  let mut escaped = String::new();
  for c in quoted.chars() {
    if c.is_control() {
      escaped.push_str(&format!("\\u{:04X}", c as u32));
    } else {
      escaped.push(c);
    }
  }
  escaped
}

fn wrap(prefix: &str, value: String, suffix: &str) -> String {
  if value.is_empty() {
    value
  } else {
    format!("{prefix}{value}{suffix}")
  }
}
