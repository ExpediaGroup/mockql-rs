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

use super::super::get_references::ReferenceIndex;
use super::super::utilities::matches_pattern;
use super::super::{ScriptResult, options, resolve_schema_coordinate};
use crate::codemode::registrar::types::{REFERENCE_KINDS, Reference};
use apollo_compiler::Schema;
use rhai::{Array, Dynamic, INT, Map};

pub(super) const DEFAULT_LIMIT: usize = 20;
pub(super) const MAX_LIMIT: usize = 50;
pub(super) const KINDS: &[&str] = REFERENCE_KINDS;

struct Request {
  kinds: Vec<&'static str>,
  pattern: String,
  limit: usize,
}

impl Request {
  fn parse(mut options: Map) -> ScriptResult<Self> {
    let limit = options::take_limit(&mut options, "find_references", DEFAULT_LIMIT, MAX_LIMIT)?;
    let kinds = parse_kinds(options.remove("kinds"))?;
    let pattern = parse_pattern(options.remove("pattern"))?;
    options::finish(&options, "find_references")?;
    Ok(Self { kinds, pattern, limit })
  }
}

fn parse_kinds(value: Option<Dynamic>) -> ScriptResult<Vec<&'static str>> {
  let Some(value) = value else {
    return Ok(KINDS.to_vec());
  };
  let items = value
    .as_array_ref()
    .map_err(|_| "find_references: kinds must be an array of strings")?;
  if items.is_empty() {
    return Err("find_references: kinds must be a nonempty array of strings".into());
  }
  let mut kinds = Vec::new();
  for item in items.iter() {
    let name = item
      .as_immutable_string_ref()
      .map_err(|_| "find_references: every kind must be a string")?;
    let name = name.as_str();
    let Some(&kind) = KINDS.iter().find(|&&kind| kind == name) else {
      return Err(format!("find_references: unknown kind `{name}`; use {}", KINDS.join(", ")).into());
    };
    if !kinds.contains(&kind) {
      kinds.push(kind);
    }
  }
  Ok(kinds)
}

fn parse_pattern(value: Option<Dynamic>) -> ScriptResult<String> {
  let Some(value) = value else {
    return Ok(String::new());
  };
  let pattern = value
    .as_immutable_string_ref()
    .map_err(|_| "find_references: pattern must be a string")?;
  Ok(pattern.as_str().to_owned())
}

pub(super) fn find_references(
  schema: &Schema,
  references: &ReferenceIndex,
  name: &str,
  options: Map,
) -> ScriptResult<Map> {
  let request = Request::parse(options)?;
  let refs = references.lookup(schema, "find_references", name)?;
  let mut matches: Vec<(&str, &'static str)> = refs
    .entries()
    .filter(|(coordinate, kind)| request.kinds.contains(kind) && matches_pattern(coordinate, &request.pattern))
    .collect();
  matches.sort_by(|a, b| a.0.cmp(b.0));
  let total = matches.len();
  let truncated = total > request.limit;
  let items = matches
    .into_iter()
    .take(request.limit)
    .map(|(coordinate, kind)| {
      let definition = resolve_schema_coordinate::lookup(schema, coordinate)?;
      let reference = Reference::try_new("find_references", coordinate.to_owned(), kind, definition)?;
      Ok(Dynamic::from(reference))
    })
    .collect::<ScriptResult<Array>>()?;
  Ok(Map::from_iter([
    ("total".into(), Dynamic::from_int(total as INT)),
    ("truncated".into(), truncated.into()),
    ("items".into(), Dynamic::from_array(items)),
  ]))
}
