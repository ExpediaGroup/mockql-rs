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

//! Validate Rhai arguments before the first search builds the index.

use super::super::ScriptResult;
use super::super::get_type::lookup_type;
use crate::codemode::registrar::types::type_kind;
use crate::codemode::registrar::{DEFAULT_SEARCH_LIMIT, MAX_PHRASE_BYTES, MAX_SEARCH_LIMIT, SEARCH_KINDS};
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use rhai::{Dynamic, Map};

#[derive(Clone, Debug)]
pub(super) struct SearchRequest {
  pub query: String,
  pub kinds: Vec<&'static str>,
  pub owner: Option<String>,
  pub limit: usize,
  pub fuzzy: bool,
}

impl SearchRequest {
  pub(super) fn parse(query: Dynamic, mut options: Map) -> ScriptResult<Vec<Self>> {
    let mut queries = super::super::options::intents(query, "search_schema")?;
    Self::combine(&mut queries);
    let limit =
      super::super::options::take_limit(&mut options, "search_schema", DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT)?;
    let owner = match options.remove("on") {
      Some(value) => Some(
        value
          .as_immutable_string_ref()
          .map_err(|_| "search_schema: option `on` must be a type name string")?
          .to_string(),
      ),
      None => None,
    };
    let fuzzy = match options.remove("fuzzy") {
      Some(value) => value.as_bool().map_err(|_| "search_schema: fuzzy must be a boolean")?,
      None => false,
    };
    let mut kinds = parse_kinds(options.remove("kinds"))?;
    if let Some(key) = options.keys().next() {
      return Err(format!("search_schema: unknown option `{key}`; use kinds, limit, on or fuzzy").into());
    }
    if owner.is_some() {
      if kinds.is_empty() {
        kinds.push("field");
      } else if kinds != ["field"] {
        return Err("search_schema: `on` searches output fields only; omit kinds or use kinds: [\"field\"]".into());
      }
    }
    Ok(
      queries
        .into_iter()
        .map(|query| Self {
          query,
          kinds: kinds.clone(),
          owner: owner.clone(),
          limit,
          fuzzy,
        })
        .collect(),
    )
  }

  pub(super) fn combine(queries: &mut Vec<String>) {
    if queries.len() > 1 {
      let joined = queries.join(" ");
      if joined.len() <= MAX_PHRASE_BYTES {
        queries.push(joined);
      }
    }
  }

  pub(super) fn fields(query: String) -> Self {
    Self {
      query,
      kinds: vec!["field"],
      owner: None,
      limit: MAX_SEARCH_LIMIT,
      fuzzy: false,
    }
  }

  pub(super) fn validate_owner(&self, schema: &Schema) -> ScriptResult<()> {
    let Some(owner) = self.owner.as_deref() else {
      return Ok(());
    };
    let ty = lookup_type(schema, "search_schema", owner)?;
    match ty {
      ExtendedType::Object(_) | ExtendedType::Interface(_) => Ok(()),
      _ => Err(
        format!(
          "search_schema: `on` must name an object or interface; `{owner}` has kind {}",
          type_kind(ty)
        )
        .into(),
      ),
    }
  }
}

fn parse_kinds(value: Option<Dynamic>) -> ScriptResult<Vec<&'static str>> {
  let Some(value) = value else {
    return Ok(Vec::new());
  };
  let items = value
    .as_array_ref()
    .map_err(|_| "search_schema: kinds must be an array of strings")?;
  if items.is_empty() {
    return Err("search_schema: omit kinds to include all schema elements".into());
  }
  let mut kinds = Vec::new();
  for item in items.iter() {
    let name = item
      .as_immutable_string_ref()
      .map_err(|_| "search_schema: every kind must be a string")?;
    let name = name.as_str();
    let canonical = match name {
      "type" => "object",
      "input" => "input_object",
      "enumValue" => "enum_value",
      _ => name,
    };
    let Some(&kind) = SEARCH_KINDS.iter().find(|&&kind| kind == canonical) else {
      return Err(format!("search_schema: unknown kind `{name}`; use {}", SEARCH_KINDS.join(", ")).into());
    };
    if !kinds.contains(&kind) {
      kinds.push(kind);
    }
  }
  Ok(kinds)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn trims_query() {
    let request = SearchRequest::parse(" forks ".into(), Map::new()).unwrap();
    assert_eq!(request[0].query, "forks");
  }

  #[test]
  fn counts_utf8_bytes_before_trimming() {
    let phrase = "é".repeat(250);
    assert!(SearchRequest::parse(phrase.clone().into(), Map::new()).is_ok());
    assert!(SearchRequest::parse(format!(" {phrase}").into(), Map::new()).is_err());
  }

  #[test]
  fn accepts_common_kind_aliases() {
    for (alias, canonical) in [
      ("type", "object"),
      ("input", "input_object"),
      ("enumValue", "enum_value"),
    ] {
      let options = Map::from_iter([("kinds".into(), Dynamic::from_iter([alias]))]);
      let request = SearchRequest::parse("query".into(), options).unwrap();
      assert_eq!(request[0].kinds, [canonical]);
    }
  }

  #[test]
  fn invalid_options_identify_the_problem() {
    for (key, value, message) in [
      ("limits", Dynamic::from_int(5), "unknown option `limits`"),
      ("kinds", Dynamic::from_iter(["feild"]), "unknown kind `feild`"),
      ("limit", Dynamic::from_int(51), "limit must be an integer from 1 to 50"),
    ] {
      let options = Map::from_iter([(key.into(), value)]);
      let error = SearchRequest::parse("project".into(), options).unwrap_err();
      assert!(error.to_string().contains(message), "{error}");
    }
  }
}
