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
use super::index::{SearchIndex, fuse};
use super::request::SearchRequest;
use crate::codemode::registrar::types::SearchResult;
use apollo_compiler::Schema;
use apollo_compiler::collections::IndexSet;
use apollo_compiler::validation::Valid;
use rhai::{Array, Dynamic, Map};
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) fn search_schema(
  schema: &Rc<Valid<Schema>>,
  cache: &SharedIndex,
  query: Dynamic,
  options: Map,
) -> ScriptResult<Array> {
  let requests = SearchRequest::parse(query, options)?;
  requests[0].validate_owner(schema)?;
  let index = built(schema, &cache.text, "search_schema")?;
  let candidates = index
    .search_many(requests, cache)
    .map_err(|e| format!("search_schema: {e}"))?;
  candidates
    .into_iter()
    .map(|candidate| {
      let definition = resolve_schema_coordinate::lookup(schema, &candidate.coordinate)?;
      let result = SearchResult::try_new("search_schema", candidate.coordinate, candidate.kind, definition)?;
      Ok(Dynamic::from(result))
    })
    .collect()
}

impl SharedIndex {
  pub(in super::super) fn alternative_fields(&self, schema: &Rc<Valid<Schema>>, word: &str) -> ScriptResult<Vec<&str>> {
    built(schema, &self.text, "slice_schema")?
      .alternatives(word, self)
      .map_err(|e| format!("slice_schema: {e}").into())
  }
}

/// Reserve the first hit per topic before ranking shared fields.
pub(in super::super) fn ranked_fields<'i>(
  schema: &Rc<Valid<Schema>>,
  cache: &'i SharedIndex,
  intents: Vec<String>,
  owners: &Parents<'_>,
) -> ScriptResult<Vec<&'i str>> {
  let index = built(schema, &cache.text, "slice_schema")?;
  let query = owners.first().is_some_and(|(&root, _)| {
    schema
      .root_operation(apollo_compiler::ast::OperationType::Query)
      .is_some_and(|name| name.as_str() == root)
  });
  let keyword = query && intents.len() == 1;
  let combine = query && intents.iter().all(|intent| !intent.contains('.'));
  let mut rankings = intents
    .into_iter()
    .map(|term| {
      let request = SearchRequest::fields(term);
      index
        .slice_fields(&request, owners, keyword, query.then_some(cache))
        .map_err(|e| format!("slice_schema: {e}"))
    })
    .collect::<Result<Vec<_>, _>>()?;
  if rankings.len() == 1 {
    return Ok(rankings.pop().expect("one intent"));
  }
  let mut fields = IndexSet::default();
  if combine {
    fields.extend(rankings.iter().filter_map(|list| list.first().copied()));
    fields.extend(fuse(&rankings));
  } else {
    // Preserve explicit path and command order.
    for rank in 0..rankings.iter().map(Vec::len).max().unwrap_or_default() {
      fields.extend(rankings.iter().filter_map(|list| list.get(rank).copied()));
    }
  }
  Ok(fields.into_iter().collect())
}

// Every caller shares one build attempt per schema, including a failed build.
pub(super) fn built<'a>(
  schema: &Rc<Valid<Schema>>,
  index: &'a OnceCell<tantivy::Result<SearchIndex>>,
  function: &str,
) -> ScriptResult<&'a SearchIndex> {
  index
    .get_or_init(|| SearchIndex::build(Rc::clone(schema)))
    .as_ref()
    .map_err(|e| format!("{function}: index build failed: {e}").into())
}
