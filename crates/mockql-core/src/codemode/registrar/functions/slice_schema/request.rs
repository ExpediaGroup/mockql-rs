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
use super::super::options;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use rhai::{Dynamic, Map};

const CALLER: &str = "slice_schema";
pub(super) const SHORT_WORDS: usize = 7;
pub(super) const DEFAULT_MAX_BYTES: usize = 22 * 1024;
pub(super) const WORD_BYTES: usize = 32 * 1024;
pub(super) const MAX_BYTES: usize = 38 * 1024;

#[derive(Debug)]
pub(super) struct SliceRequest {
  pub(super) intents: Vec<String>,
  pub(super) operation: OperationType,
  pub(super) max_bytes: usize,
}

impl SliceRequest {
  pub(super) fn parse(intent: Dynamic, mut options: Map) -> ScriptResult<Self> {
    let intents = options::intents(intent, CALLER)?;
    let budget = options.remove("max_bytes");
    let operation = match options.remove("operation") {
      Some(value) => parse_operation(&value)?,
      None => OperationType::Query,
    };
    let max_bytes = match budget {
      Some(value) => value
        .as_int()
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_BYTES).contains(n))
        .ok_or_else(|| format!("{CALLER}: max_bytes must be an integer from 1 to {MAX_BYTES}"))?,
      // Leave room for alternative paths when a single keyword is ambiguous.
      None => match intents.as_slice() {
        [s] if (2..=SHORT_WORDS).contains(&s.split_whitespace().count()) => MAX_BYTES,
        [s] if operation == OperationType::Query && s.bytes().all(|c| c.is_ascii_alphabetic()) => WORD_BYTES,
        _ => DEFAULT_MAX_BYTES,
      },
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
