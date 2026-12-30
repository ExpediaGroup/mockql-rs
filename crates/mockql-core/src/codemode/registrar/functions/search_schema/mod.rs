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

//! Share the lazy schema index between ranked searches and query drafts.
//! `definition` connects Rhai request validation, coordinate collection, and ranked search.
//! `ranked_fields` reuses that index and ranking for other schema functions.

mod coordinates;
mod definition;
mod examples;
mod index;
pub(super) mod paths;
mod request;
#[cfg(test)]
mod tests;

use crate::codemode::registrar::{DEFAULT_SEARCH_LIMIT, MAX_INTENTS, MAX_PHRASE_BYTES, MAX_SEARCH_LIMIT, SEARCH_KINDS};
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, FuncRegistration, Map, Module};
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) use definition::ranked_fields;

const STOP: &str =
  "a all the which are and or for of have i is in on to at with from what how show by list first me their this do get";

pub(super) fn is_stop_word(word: &str) -> bool {
  STOP.split_ascii_whitespace().any(|w| w == word)
}

/// Exact coordinates need the query paths but can skip the full-text index.
#[derive(Default)]
pub(super) struct SharedIndex {
  pub(super) implementers: Rc<super::ImplementerIndex>,
  pub(super) paths: OnceCell<paths::Routes>,
  examples: OnceCell<paths::Routes>,
  inputs: OnceCell<paths::Inputs>,
  compounds: OnceCell<apollo_compiler::collections::HashMap<String, bool>>,
  pub(super) text: OnceCell<tantivy::Result<index::SearchIndex>>,
}

impl SharedIndex {
  pub(super) fn new(implementers: Rc<super::ImplementerIndex>) -> Self {
    Self {
      implementers,
      ..Default::default()
    }
  }
}

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, index: Rc<SharedIndex>) {
  let schema = Rc::clone(schema);
  let examples = Rc::clone(&schema);
  let cache = Rc::clone(&index);
  FuncRegistration::new("query_examples")
    .in_global_namespace()
    .with_params_info(["intent: String | [String]", "[Map]"])
    .with_comments([
      "/// Get up to three locally validated {coordinate, query} drafts. Use a phrase or an array of 1–4 clues or exact Owner.field coordinates.",
      "/// Try query_examples(\"orders status code total\") for a relationship, filter and two outputs. Check the path. Connected coordinates can share a draft.",
      "/// Supply all declared variables, including filters. Replace __typename as needed. No query is sent.",
    ])
    .set_into_module(module, move |intent: Dynamic| {
      examples::query_examples(&examples, &cache, intent)
    });
  let search = Rc::new(move |query: Dynamic, options: Map| definition::search_schema(&schema, &index, query, options));
  let plain = Rc::clone(&search);
  FuncRegistration::new("search_schema")
    .in_global_namespace()
    .with_params_info(["query: String | [String]", "[SearchResult]"])
    .with_comments([
      &format!("/// Search a string or 1–{MAX_INTENTS} phrases (each ≤{MAX_PHRASE_BYTES} UTF-8 bytes). Arrays favor hits ranked highly across phrases and their combined text, under one limit."),
      "/// Try \"order total\". Phrases mix fields, types and other matches. Return hits for compact JSON or inspect hit.definition at hit.coordinate.",
    ])
    .set_into_module(module, move |query: Dynamic| plain(query, Map::new()));
  FuncRegistration::new("search_schema")
    .in_global_namespace()
    .with_params_info(["query: String | [String]", "options: Map", "[SearchResult]"])
    .with_comments([
      &format!(
        "/// Field-only phrases follow return types. Object/interface searches accept type names and field clues. Options: #{{kinds: [\"field\"], limit: {DEFAULT_SEARCH_LIMIT}, on: \"OwnerType\"}}."
      ),
      "/// Pass `fuzzy: true` to suggest output fields one edit from a misspelled name (4–64 letters). Use `on` to narrow the search.",
      "/// `on` takes an exact case-sensitive object or interface name, implies kinds: [\"field\"], and ranks that owner's output fields lexically (no return-type graph) before the limit.",
      &format!(
        "/// Limit 1–{MAX_SEARCH_LIMIT}, default {DEFAULT_SEARCH_LIMIT}. Kinds: {}.",
        SEARCH_KINDS.join(", ")
      ),
    ])
    .set_into_module(module, move |query: Dynamic, options: Map| search(query, options));
}
