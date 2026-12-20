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

//! Resolve only the coordinates that survive ranking and the result limit.

use super::super::{ScriptResult, resolve_schema_coordinate, shortest_path::Parents};
use super::SharedIndex;
use super::index::SearchIndex;
use super::request::SearchRequest;
use crate::codemode::registrar::MAX_SEARCH_LIMIT;
use crate::codemode::registrar::types::SearchResult;
use apollo_compiler::Schema;
use apollo_compiler::collections::IndexSet;
use apollo_compiler::validation::Valid;
use rhai::{Array, Dynamic, Map};
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) fn search_schema(
  schema: &Rc<Valid<Schema>>,
  index: &OnceCell<tantivy::Result<SearchIndex>>,
  query: Dynamic,
  options: Map,
) -> ScriptResult<Array> {
  let request = SearchRequest::parse(query, options)?;
  request.validate_owner(schema)?;
  let index = built(schema, index, "search_schema")?;
  let candidates = index.search(&request).map_err(|e| format!("search_schema: {e}"))?;
  candidates
    .into_iter()
    .map(|candidate| {
      let definition = resolve_schema_coordinate::lookup(schema, &candidate.coordinate)?;
      let result = SearchResult::try_new("search_schema", candidate.coordinate, candidate.kind, definition)?;
      Ok(Dynamic::from(result))
    })
    .collect()
}

/// Rank output fields for each already validated intent, then interleave the rankings round-robin,
/// keeping the first occurrence of each coordinate.
pub(in super::super) fn ranked_fields(
  schema: &Rc<Valid<Schema>>,
  index: &SharedIndex,
  intents: Vec<String>,
  owners: &Parents<'_>,
) -> ScriptResult<Vec<String>> {
  let index = built(schema, index, "slice_schema")?;
  let mut rankings = intents
    .into_iter()
    .map(|query| {
      let request = SearchRequest {
        query,
        kinds: vec!["field"],
        owner: None,
        limit: MAX_SEARCH_LIMIT,
      };
      index
        .slice_fields(&request, owners)
        .map(Vec::into_iter)
        .map_err(|e| format!("slice_schema: {e}"))
    })
    .collect::<Result<Vec<_>, _>>()?;
  let mut fields = IndexSet::default();
  for _ in 0..MAX_SEARCH_LIMIT {
    for candidate in rankings.iter_mut().filter_map(Iterator::next) {
      fields.insert(candidate.coordinate);
    }
  }
  Ok(fields.into_iter().collect())
}

// Every caller shares one build attempt per schema, including a failed build.
fn built<'a>(
  schema: &Rc<Valid<Schema>>,
  index: &'a OnceCell<tantivy::Result<SearchIndex>>,
  function: &str,
) -> ScriptResult<&'a SearchIndex> {
  index
    .get_or_init(|| SearchIndex::build(Rc::clone(schema)))
    .as_ref()
    .map_err(|e| format!("{function}: index build failed: {e}").into())
}
