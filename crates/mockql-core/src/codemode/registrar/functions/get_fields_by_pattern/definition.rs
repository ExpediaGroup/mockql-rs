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

use super::super::ScriptResult;
use super::super::get_fields::{fields, matching_fields};
use super::super::get_type::lookup_type;
use super::super::utilities::matches_pattern;
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use rhai::{Array, Dynamic, ImmutableString};

const CALLER: &str = "get_fields_by_pattern";
const MAX_PATTERNS: usize = 50;

pub(super) fn by_pattern(ty: &ExtendedType, pattern: &str) -> Dynamic {
  Dynamic::from_iter(matching_fields(ty, pattern))
}

pub(super) fn by_patterns(ty: &ExtendedType, patterns: Array) -> ScriptResult<Dynamic> {
  let patterns = parse_patterns(patterns)?;
  Ok(Dynamic::from_iter(
    fields(ty)
      .into_iter()
      .flatten()
      .filter(|(name, _)| {
        patterns
          .iter()
          .any(|pattern| matches_pattern(name.as_str(), pattern.as_str()))
      })
      .map(|(_, field)| field.node.clone()),
  ))
}

pub(super) fn by_name(schema: &Schema, name: &str, pattern: &str) -> ScriptResult<Dynamic> {
  Ok(by_pattern(lookup(schema, name)?, pattern))
}

pub(super) fn by_name_patterns(schema: &Schema, name: &str, patterns: Array) -> ScriptResult<Dynamic> {
  by_patterns(lookup(schema, name)?, patterns)
}

fn lookup<'s>(schema: &'s Schema, name: &str) -> ScriptResult<&'s ExtendedType> {
  lookup_type(schema, CALLER, name)
}

fn parse_patterns(patterns: Array) -> ScriptResult<Vec<ImmutableString>> {
  if !(1..=MAX_PATTERNS).contains(&patterns.len()) {
    return Err(format!("{CALLER}: patterns must contain 1 to {MAX_PATTERNS} strings").into());
  }
  let mut parsed = Vec::with_capacity(patterns.len());
  for pattern in patterns {
    let Ok(pattern) = pattern.into_immutable_string() else {
      return Err(format!("{CALLER}: every pattern must be a string").into());
    };
    parsed.push(pattern);
  }
  Ok(parsed)
}
