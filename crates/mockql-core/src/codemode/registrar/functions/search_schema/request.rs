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
use crate::codemode::registrar::{
  DEFAULT_SEARCH_LIMIT, MAX_PHRASE_BYTES, MAX_SEARCH_LIMIT, MAX_SEARCH_PHRASES, SEARCH_KINDS,
};
use rhai::{Dynamic, Map};

#[derive(Debug)]
pub(super) struct SearchRequest {
  pub phrases: Vec<String>,
  pub kinds: Vec<&'static str>,
  pub limit: usize,
}

impl SearchRequest {
  pub(super) fn parse(query: Dynamic, mut options: Map) -> ScriptResult<Self> {
    let phrases = parse_phrases(query)?;
    let limit = match options.remove("limit") {
      Some(value) => value
        .as_int()
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_SEARCH_LIMIT).contains(n))
        .ok_or_else(|| format!("search_schema: limit must be an integer from 1 to {MAX_SEARCH_LIMIT}"))?,
      None => DEFAULT_SEARCH_LIMIT,
    };
    let kinds = parse_kinds(options.remove("kinds"))?;
    if let Some(key) = options.keys().next() {
      return Err(format!("search_schema: unknown option `{key}`; use kinds or limit").into());
    }
    Ok(Self { phrases, kinds, limit })
  }
}

fn parse_phrases(query: Dynamic) -> ScriptResult<Vec<String>> {
  let phrases = if query.is_string() {
    vec![query]
  } else {
    query
      .into_array()
      .map_err(|_| "search_schema: pass a string or an array of phrases")?
  };
  if !(1..=MAX_SEARCH_PHRASES).contains(&phrases.len()) {
    return Err(format!("search_schema: pass 1–{MAX_SEARCH_PHRASES} phrases").into());
  }
  let mut unique = Vec::new();
  for phrase in phrases {
    let phrase = phrase
      .as_immutable_string_ref()
      .map_err(|_| "search_schema: every phrase must be a string")?;
    // The byte limit applies to the supplied phrase, not just the text we search.
    let text = phrase.trim();
    if text.is_empty() || phrase.len() > MAX_PHRASE_BYTES {
      return Err(
        format!("search_schema: each phrase must be nonblank and at most {MAX_PHRASE_BYTES} UTF-8 bytes").into(),
      );
    }
    if !unique.iter().any(|existing| existing == text) {
      unique.push(text.to_owned());
    }
  }
  Ok(unique)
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
    let Some(&kind) = SEARCH_KINDS.iter().find(|&&kind| kind == name) else {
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
  fn repeated_phrases_do_not_get_extra_votes() {
    let phrases = Dynamic::from_iter([" forks ", "owner", "forks"]);
    let request = SearchRequest::parse(phrases, Map::new()).unwrap();
    assert_eq!(request.phrases, ["forks", "owner"]);
  }

  #[test]
  fn counts_utf8_bytes_before_trimming() {
    let phrase = "é".repeat(250);
    assert!(parse_phrases(phrase.clone().into()).is_ok());
    assert!(parse_phrases(format!(" {phrase}").into()).is_err());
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
