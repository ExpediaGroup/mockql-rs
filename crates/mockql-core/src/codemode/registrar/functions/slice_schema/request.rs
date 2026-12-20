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

//! Validate Rhai arguments and the requested root before the first slice builds the index.

use super::super::ScriptResult;
use crate::codemode::registrar::MAX_PHRASE_BYTES;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use rhai::{Dynamic, Map};

const CALLER: &str = "slice_schema";
pub(super) const MAX_INTENTS: usize = 4;
pub(super) const DEFAULT_MAX_BYTES: usize = 10_000;
pub(super) const MAX_BYTES: usize = 16_000;

#[derive(Debug)]
pub(super) struct SliceRequest {
  pub(super) intents: Vec<String>,
  pub(super) operation: OperationType,
  pub(super) max_bytes: usize,
}

impl SliceRequest {
  pub(super) fn parse(intent: Dynamic, mut options: Map) -> ScriptResult<Self> {
    let intents = parse_intents(intent)?;
    let max_bytes = match options.remove("max_bytes") {
      Some(value) => value
        .as_int()
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_BYTES).contains(n))
        .ok_or_else(|| format!("{CALLER}: max_bytes must be an integer from 1 to {MAX_BYTES}"))?,
      None => DEFAULT_MAX_BYTES,
    };
    let operation = match options.remove("operation") {
      Some(value) => parse_operation(&value)?,
      None => OperationType::Query,
    };
    if let Some(key) = options.keys().next() {
      return Err(format!("{CALLER}: unknown option `{key}`; use max_bytes or operation").into());
    }
    Ok(Self {
      intents,
      operation,
      max_bytes,
    })
  }

  pub(super) fn root<'s>(&self, schema: &'s Schema) -> ScriptResult<&'s str> {
    schema
      .root_operation(self.operation)
      .map(|name| name.as_str())
      .ok_or_else(|| format!("{CALLER}: schema has no {} root type", self.operation).into())
  }
}

fn parse_intents(intent: Dynamic) -> ScriptResult<Vec<String>> {
  if intent.is_string() {
    return Ok(vec![parse_intent(&intent)?]);
  }
  let shape = || format!("{CALLER}: intent must be a string or an array of 1 to {MAX_INTENTS} strings");
  let items = intent.as_array_ref().map_err(|_| shape())?;
  if !(1..=MAX_INTENTS).contains(&items.len()) {
    return Err(shape().into());
  }
  items.iter().map(parse_intent).collect()
}

fn parse_intent(value: &Dynamic) -> ScriptResult<String> {
  let text = value
    .as_immutable_string_ref()
    .map_err(|_| format!("{CALLER}: every intent must be a string"))?;
  if text.len() > MAX_PHRASE_BYTES || text.trim().is_empty() {
    return Err(format!("{CALLER}: each intent must be nonblank and at most {MAX_PHRASE_BYTES} UTF-8 bytes").into());
  }
  Ok(text.trim().to_owned())
}

fn parse_operation(value: &Dynamic) -> ScriptResult<OperationType> {
  let message = || format!("{CALLER}: operation must be \"query\", \"mutation\" or \"subscription\"");
  let name = value.as_immutable_string_ref().map_err(|_| message())?;
  match name.as_str() {
    "query" => Ok(OperationType::Query),
    "mutation" => Ok(OperationType::Mutation),
    "subscription" => Ok(OperationType::Subscription),
    _ => Err(message().into()),
  }
}
