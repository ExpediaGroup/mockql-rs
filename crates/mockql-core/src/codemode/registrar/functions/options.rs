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

//! Shared validation for strictly typed Rhai function options.

use super::ScriptResult;
use crate::codemode::registrar::{MAX_INTENTS, MAX_PHRASE_BYTES};
use rhai::{Dynamic, Map};

pub(super) fn take_limit(options: &mut Map, caller: &str, default: usize, max: usize) -> super::ScriptResult<usize> {
  let Some(value) = options.remove("limit") else {
    return Ok(default);
  };
  value
    .as_int()
    .ok()
    .and_then(|n| usize::try_from(n).ok())
    .filter(|n| (1..=max).contains(n))
    .ok_or_else(|| format!("{caller}: limit must be an integer from 1 to {max}").into())
}

pub(super) fn finish(options: &Map, caller: &str) -> super::ScriptResult<()> {
  if let Some(key) = options.keys().next() {
    return Err(format!("{caller}: unknown option `{key}`").into());
  }
  Ok(())
}

pub(super) fn intents(intent: Dynamic, caller: &str) -> ScriptResult<Vec<String>> {
  let mut terms = Vec::new();
  for term in phrases(intent, caller)? {
    if !terms.contains(&term) {
      terms.push(term);
    }
  }
  Ok(terms)
}

// A nested query can name the same relationship more than once.
pub(super) fn phrases(intent: Dynamic, caller: &str) -> ScriptResult<Vec<String>> {
  if intent.is_string() {
    return Ok(vec![parse_intent(&intent, caller)?]);
  }
  let shape = || format!("{caller}: intent must be a string or an array of 1 to {MAX_INTENTS} strings");
  let items = intent.as_array_ref().map_err(|_| shape())?;
  if !(1..=MAX_INTENTS).contains(&items.len()) {
    return Err(shape().into());
  }
  items.iter().map(|item| parse_intent(item, caller)).collect()
}

fn parse_intent(value: &Dynamic, caller: &str) -> ScriptResult<String> {
  let text = value
    .as_immutable_string_ref()
    .map_err(|_| format!("{caller}: every intent must be a string"))?;
  if text.len() > MAX_PHRASE_BYTES || text.trim().is_empty() {
    return Err(format!("{caller}: each intent must be nonblank and at most {MAX_PHRASE_BYTES} UTF-8 bytes").into());
  }
  Ok(text.trim().to_owned())
}
