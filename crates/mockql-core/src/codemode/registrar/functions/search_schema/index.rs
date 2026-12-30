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

//! Index coordinates in memory and rank matches with BM25 and schema relationships.

mod graph;

use super::super::{
  get_fields::{VIEWER_FIELDS, connection, fields, refers_to_viewer},
  shortest_path::Parents,
};
use super::coordinates::{self, Candidate};
use super::request::SearchRequest;
use crate::codemode::registrar::{DEFAULT_SEARCH_LIMIT, MAX_INTENTS, MAX_SEARCH_LIMIT};
use apollo_compiler::collections::{HashMap, IndexMap, IndexSet};
use apollo_compiler::{Schema, validation::Valid};
use std::cell::{OnceCell, RefCell};
use std::hash::Hash;
use std::rc::Rc;
use std::sync::Arc;
use tantivy::collector::sort_key::{SortBySimilarityScore, SortByStaticFastValue};
use tantivy::collector::{FilterCollector, TopDocs};
use tantivy::query::{BooleanQuery, BoostQuery, ConstScoreQuery, FuzzyTermQuery, Query, TermQuery, TermSetQuery};
use tantivy::schema::{FAST, Field, IndexRecordOption, STRING, TextFieldIndexing, TextOptions};
use tantivy::{Order, Searcher, TantivyError, Term, doc};

const WRITER_BYTES_PER_THREAD: usize = 16_000_000;
const ID_FIELD: &str = "id";

#[derive(Hash, PartialEq, Eq)]
enum FieldFilter {
  Reachable(String),
  Examples,
  Spelling { explicit_owner: bool },
}

// Named by `SharedIndex`; fields and methods stay private to `search_schema`.
pub(in super::super) struct SearchIndex {
  schema: Rc<Valid<Schema>>,
  graph: OnceCell<graph::Graph>,
  allowed: RefCell<HashMap<FieldFilter, Arc<[bool]>>>,
  searcher: Searcher,
  candidates: Vec<Candidate>,
  abbreviations: HashMap<String, Vec<usize>>,
  kind: Field,
  owner: Field,
  exact: Field,
  literal: Field,
  folded: Field,
  name: Field,
  context: Field,
  description: Field,
  verbatim: Field,
}

impl SearchIndex {
  pub(super) fn build(schema: Rc<Valid<Schema>>) -> tantivy::Result<Self> {
    let mut entries = coordinates::collect(&schema);
    let mut builder = tantivy::schema::Schema::builder();
    let id = builder.add_u64_field(ID_FIELD, FAST);
    let kind = builder.add_text_field("kind", STRING);
    let owner = builder.add_text_field("owner", STRING);
    let exact = builder.add_text_field("coordinate", STRING);
    let literal = builder.add_text_field("literal", STRING);
    let folded = builder.add_text_field("folded", STRING);
    let text = |tokenizer| {
      TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
          .set_tokenizer(tokenizer)
          .set_index_option(IndexRecordOption::WithFreqs),
      )
    };
    // Preserve singular/plural distinctions in names. Context also includes the stemmed name.
    let name = builder.add_text_field("name", text("default"));
    let context = builder.add_text_field("context", text("en_stem"));
    let description = builder.add_text_field("description", text("en_stem"));
    let verbatim = builder.add_text_field("verbatim", STRING);
    let index = tantivy::Index::create_in_ram(builder.build());
    // Amortize a second indexing worker only on large schemas. Tantivy splits its budget per thread.
    let threads = if entries.len() < 10_000 {
      1
    } else {
      std::thread::available_parallelism().map_or(1, |n| n.get().min(2))
    };
    let mut writer = index.writer_with_num_threads(threads, threads * WRITER_BYTES_PER_THREAD)?;

    // Lexical IDs break score ties independently of schema order and segment merges.
    entries.sort_unstable_by(|a, b| a.candidate.coordinate.cmp(&b.candidate.coordinate));
    let mut candidates = Vec::with_capacity(entries.len());
    let root = schema
      .root_operation(apollo_compiler::ast::OperationType::Query)
      .map(|n| n.as_str());
    let mut abbreviations = HashMap::<String, Vec<usize>>::default();
    for entry in entries {
      if let Some((record, plural)) = record_name(&schema, &entry) {
        let text = split_identifiers(record);
        let mut words = text.split_ascii_whitespace();
        let initials: String = words
          .clone()
          .filter_map(|w| w.chars().next())
          .map(|c| c.to_ascii_lowercase())
          .collect();
        let mut add = |key| abbreviations.entry(key).or_default().push(candidates.len());
        if (2..=4).contains(&initials.len()) {
          if plural {
            add(format!("{initials}s"));
          }
          add(initials);
        }
        // Restrict word prefixes to entry points and standalone type names.
        if entry.owner == root || entry.owner.is_none() && !text.contains(' ') {
          let first = words.next().unwrap_or_default();
          for n in 3..=4 {
            if first.len() >= n + 2 {
              let prefix = first[..n].to_ascii_lowercase();
              if plural && entry.owner.is_some() {
                add(format!("{prefix}s"));
              }
              add(prefix);
            }
          }
        }
      }
      let split_name = split_identifiers(entry.name);
      let mut document = doc!(
        id => candidates.len() as u64,
        kind => entry.candidate.kind,
        exact => entry.candidate.coordinate.as_str(),
        literal => entry.name,
        folded => fold(entry.name),
        name => split_name.as_str(),
        context => split_identifiers(&entry.candidate.coordinate),
      );
      if let Some(entry_owner) = entry.owner {
        document.add_text(owner, entry_owner);
        // A one-word lookup may have lost the owner's capitalization and word boundaries.
        if split_identifiers(entry_owner).contains(' ') {
          document.add_text(context, fold(entry_owner));
        }
      }
      if entry.name != entry.candidate.coordinate {
        document.add_text(folded, fold(&entry.candidate.coordinate));
      }
      if !entry.related_names.is_empty() {
        document.add_text(context, split_identifiers(&entry.related_names.join(" ")));
      }
      if let Some(desc) = entry.description {
        let split = split_identifiers(desc);
        // Preserve the original spelling of identifiers such as "AirMiles" in field descriptions.
        if entry.owner.is_some() && split.len() != desc.len() {
          for word in desc.split(|c: char| !c.is_ascii_alphanumeric()) {
            if word.bytes().skip(1).any(|b| b.is_ascii_uppercase()) {
              document.add_text(verbatim, word.to_ascii_lowercase());
            }
          }
        }
        // A list of parcelNames can answer "parcels" if the description confirms that reading.
        if let Some(owner) = entry.owner
          && let Some((noun, suffix)) = split_name.split_once(' ')
          && noun.len() >= 3
          && !suffix.contains(' ')
          && let Some(field) = fields(&schema.types[owner]).and_then(|f| f.get(entry.name))
          && field.ty.is_list()
          && !field.directives.has("deprecated")
        {
          for w in inflections(&noun.to_ascii_lowercase()).filter(|w| w.len() > noun.len()) {
            if desc
              .split(|c: char| !c.is_alphanumeric())
              .any(|s| s.eq_ignore_ascii_case(&w))
            {
              document.add_text(verbatim, format!("+{w}"));
            }
          }
        }
        // Keep plain hyphenated terms searchable when the caller omits the hyphen.
        if entry.candidate.kind == "field" && desc.contains('-') {
          for token in desc.split_whitespace() {
            let plain = token
              .trim_start_matches(['(', '“', '"', '\'', '['])
              .trim_end_matches([']', ')', ',', '.', ';', ':', '!', '?', '\'', '"', '”']);
            if let Some((a, b)) = plain.split_once('-')
              && [a, b]
                .iter()
                .all(|s| s.len() >= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
            {
              document.add_text(verbatim, format!("-{a}{b}").to_ascii_lowercase());
            }
          }
        }
        document.add_text(description, split);
      }
      writer.add_document(document)?;
      candidates.push(entry.candidate);
    }
    for ids in abbreviations.values_mut() {
      ids.sort_by_key(|&id| {
        candidates[id]
          .coordinate
          .split_once('.')
          .is_none_or(|(t, _)| Some(t) != root)
      });
      ids.dedup();
    }
    writer.commit()?;
    Ok(Self {
      schema,
      graph: OnceCell::new(),
      allowed: RefCell::default(),
      searcher: index.reader()?.searcher(),
      abbreviations,
      candidates,
      kind,
      owner,
      exact,
      literal,
      folded,
      name,
      context,
      description,
      verbatim,
    })
  }

  pub(super) fn search_many(
    &self,
    mut requests: Vec<SearchRequest>,
    cache: &super::SharedIndex,
  ) -> tantivy::Result<Vec<Candidate>> {
    let limit = requests[0].limit;
    let ids = if requests.len() == 1 {
      self.ranked(&requests[0], cache)?
    } else {
      let mut lists = Vec::with_capacity(requests.len());
      for request in &mut requests {
        request.limit = MAX_SEARCH_LIMIT;
        lists.push(self.ranked(request, cache)?);
      }
      fuse(&lists).take(limit).collect()
    };
    Ok(ids.into_iter().map(|id| self.candidates[id].clone()).collect())
  }

  // Use the same ordering and predicate hints for a single phrase and each list in a batch.
  fn ranked(&self, request: &SearchRequest, cache: &super::SharedIndex) -> tantivy::Result<Vec<usize>> {
    let mut hits = if request.kinds == ["field"]
      && request.owner.is_none()
      && request.query.len() >= 2
      && request.query.bytes().all(|b| b.is_ascii_lowercase())
    {
      // Rerank a fixed window so changing the limit keeps the same prefix.
      let mut full = request.clone();
      full.limit = MAX_SEARCH_LIMIT;
      let hits = self.ids(&full)?;
      if full.fuzzy && !hits.first().is_some_and(|&id| self.spells(id, &full.query)) {
        hits
      } else {
        self.word_fields(&full, hits)?
      }
    } else {
      self.ids(request)?
    };
    if request.kinds == ["field"]
      && request.owner.is_none()
      && !request.fuzzy
      && let Some(path) = cache.input_path(&self.schema, &request.query, 1)
      && let Ok(id) = self.candidates.binary_search_by(|c| c.coordinate.cmp(&path.coordinate))
    {
      let key = |&i: &usize| self.candidates[i].coordinate.as_str();
      let first = hits.first().map(key);
      let keep = if path.leads(&request.query, first) {
        // A matching scalar may be the requested answer rather than a filter.
        usize::from(first.is_some_and(|s| self.leaf_field(s)))
      } else if hits.iter().take(3).map(key).any(|s| {
        s.split_once('.').is_some_and(|(_, name)| {
          name.eq_ignore_ascii_case(&request.query)
            || split_identifiers(name)
              .split_ascii_whitespace()
              .any(|w| w.eq_ignore_ascii_case(&request.query))
        })
      }) {
        5
      } else {
        3
      };
      let slot = hits.len().min(keep);
      if !hits[..slot].contains(&id) {
        hits.retain(|&i| i != id);
        hits.insert(slot, id);
      }
    }
    if hits.is_empty() {
      hits = self.fallback_fields(request, cache)?;
    }
    hits.truncate(request.limit);
    Ok(hits)
  }

  fn fallback_fields(&self, request: &SearchRequest, cache: &super::SharedIndex) -> tantivy::Result<Vec<usize>> {
    if request.owner.is_some() || !(request.kinds.is_empty() || request.kinds == ["field"]) {
      return Ok(Vec::new());
    }
    if let Some(path) = cache.documented_path(&self.schema, &request.query)
      && let Ok(id) = self.candidates.binary_search_by(|c| c.coordinate.cmp(&path.coordinate))
    {
      return Ok(vec![id]);
    }
    self.variant_fields(&request.query, cache)
  }

  fn ids(&self, request: &SearchRequest) -> tantivy::Result<Vec<usize>> {
    let ids = match self.discover(request, None)? {
      Some(ids) => ids,
      None => self.lexical(&request.query, &request.kinds, request.owner.as_deref(), request.limit)?,
    };
    let ids = self.with_abbreviations(request, ids, None);
    if request.fuzzy
      && let Some(mut near) = self.near_fields(request, &ids)?
    {
      near.extend(ids);
      return Ok(near.into_iter().take(request.limit).collect());
    }
    Ok(ids)
  }

  fn near_fields(&self, request: &SearchRequest, hits: &[usize]) -> tantivy::Result<Option<IndexSet<usize>>> {
    use apollo_compiler::ast::OperationType::{Mutation, Subscription};
    if !request.kinds.is_empty() && !request.kinds.contains(&"field") {
      return Ok(None);
    }
    let (owner, name) = match request.query.split_once('.') {
      Some((ty, _)) if request.owner.as_deref().is_some_and(|on| on != ty) => return Ok(None),
      Some((ty, name)) => (Some(ty), name),
      None => (request.owner.as_deref(), request.query.as_str()),
    };
    if !(4..=64).contains(&name.len()) || !name.bytes().all(|c| c.is_ascii_alphabetic()) {
      return Ok(None);
    }
    let lower = name.to_ascii_lowercase();
    if hits.first().is_some_and(|&id| {
      owner.is_none_or(|ty| {
        self.candidates[id]
          .coordinate
          .split_once('.')
          .is_some_and(|(t, _)| ty == t)
      }) && self.spells(id, &lower)
    }) {
      return Ok(None);
    }
    let term = Term::from_field_text(self.folded, &lower);
    let (filter, value) = owner.map_or((self.kind, "field"), |ty| (self.owner, ty));
    let query = BooleanQuery::intersection(vec![
      literal(filter, value, 1.0),
      Box::new(FuzzyTermQuery::new(term, 1, true)),
    ]);
    // Filter before truncation so a page of deprecated or unrelated commands cannot hide a match.
    let allowed = self.field_mask(
      FieldFilter::Spelling {
        explicit_owner: owner.is_some(),
      },
      |ty, key| {
        (owner.is_some()
          || ![Mutation, Subscription]
            .into_iter()
            .any(|op| self.schema.root_operation(op).is_some_and(|n| n.as_str() == ty)))
          && key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')
          && !fields(&self.schema.types[ty]).expect("output")[key]
            .directives
            .has("deprecated")
      },
    );
    let mut found = self.top(query, MAX_SEARCH_LIMIT, Some(allowed))?;
    // The folded index also contains qualified names such as X.name.
    found.retain(|&id| {
      let (_, key) = self.candidates[id].coordinate.split_once('.').expect("field");
      fold(key).len().abs_diff(lower.len()) <= 1
    });
    Ok(Some(found.into_iter().collect()))
  }

  fn with_abbreviations(&self, request: &SearchRequest, ids: Vec<usize>, owners: Option<&Parents<'_>>) -> Vec<usize> {
    // A speculative link can displace an entire path in a small excerpt.
    if request.owner.is_some() || owners.is_some() && !ids.is_empty() || !(2..=5).contains(&request.query.len()) {
      return ids;
    }
    let word = request.query.to_ascii_lowercase();
    let Some(links) = self.abbreviations.get(&word) else {
      return ids;
    };
    if word == "id" || super::is_stop_word(&word) {
      return ids;
    }
    let extra = links.iter().copied().filter(|&id| {
      let hit = &self.candidates[id];
      (request.kinds.is_empty() || request.kinds.contains(&hit.kind))
        && owners.is_none_or(|r| {
          hit
            .coordinate
            .split_once('.')
            .is_some_and(|(owner, _)| r.contains_key(owner))
        })
    });
    if ids.is_empty() {
      return extra.take(request.limit).collect();
    }
    // Keep the leading lexical hits. Limit aliases so a common record cannot fill the page.
    let mut hits = IndexSet::default();
    hits.extend(ids.iter().copied().take(3));
    hits.extend(extra.take(2));
    hits.extend(ids);
    hits.into_iter().take(request.limit).collect()
  }

  // A spaced name can identify any kind, including an argument or enum value.
  fn spells(&self, id: usize, name: &str) -> bool {
    let coord = &self.candidates[id].coordinate;
    !name.is_empty()
      && (letters(coord).eq(name.chars())
        || coord
          .rsplit_once(['.', '('])
          .is_some_and(|(_, member)| letters(member).eq(name.chars())))
  }

  fn spaced_name(&self, request: &SearchRequest, lexical: &[usize]) -> tantivy::Result<Option<Vec<usize>>> {
    let phrase = &request.query;
    let mut ids = IndexSet::default();
    let name: String = letters(phrase).collect();
    ids.extend(lexical.iter().copied().filter(|&id| self.spells(id, &name)));
    if ids.is_empty() {
      return Ok(None);
    }
    // "Team member" may refer to Team.members even when many types have a teamMember field.
    let first = &self.candidates[ids[0]];
    if request.limit > 1
      && let Some((owner, _)) = word_pair(phrase)
      && first.kind == "field"
      && !letters(&first.coordinate).eq(name.chars())
      && let Some(id) = self
        .discover(
          &SearchRequest {
            query: phrase.clone(),
            kinds: vec!["field"],
            owner: None,
            fuzzy: false,
            limit: 1,
          },
          None,
        )?
        .and_then(|hits| hits.first().copied())
      && self.candidates[id]
        .coordinate
        .split_once('.')
        .is_some_and(|(ty, _)| ty.eq_ignore_ascii_case(owner))
      && !ids.contains(&id)
    {
      ids.shift_insert(1, id);
    }
    ids.extend(lexical.iter().copied());
    Ok(Some(ids.into_iter().take(request.limit).collect()))
  }

  // Interleave records and fields without crowding out other kinds.
  fn interleave(
    &self,
    request: &SearchRequest,
    fields: Vec<usize>,
    types: Vec<usize>,
    lexical: Vec<usize>,
  ) -> Vec<usize> {
    let mut ids = IndexSet::default();
    let same_owner = fields.first().zip(types.first()).is_some_and(|(&f, &t)| {
      self.candidates[f]
        .coordinate
        .split_once('.')
        .is_some_and(|(owner, _)| owner == self.candidates[t].coordinate)
    });
    let lists = if word_pair(&request.query).is_some() || same_owner {
      [fields, types, lexical]
    } else {
      [types, fields, lexical]
    };
    for i in 0..request.limit {
      if ids.len() >= request.limit {
        break;
      }
      ids.extend(lists.iter().filter_map(|list| list.get(i).copied()));
    }
    ids.into_iter().take(request.limit).collect()
  }

  pub(super) fn slice_fields(
    &self,
    request: &SearchRequest,
    owners: &Parents<'_>,
    single_query: bool,
    query: Option<&super::SharedIndex>,
  ) -> tantivy::Result<Vec<&str>> {
    let viewer;
    let request = if single_query
      && self.viewer(&request.query)?.is_some()
      && self.searcher.doc_freq(&Term::from_field_text(self.folded, "whoami"))? == 0
    {
      viewer = SearchRequest::fields("whoami".into());
      &viewer
    } else {
      request
    };
    let ids = match self.discover(request, Some(owners))? {
      Some(ids) => ids,
      None => self.reachable_fields(&request.query, owners, request.limit)?,
    };
    let mut ids = self.with_abbreviations(request, ids, Some(owners));
    let word = request.query.as_str();
    if single_query && word.len() >= 3 && word.bytes().all(|c| c.is_ascii_lowercase()) {
      // Keep literal matches first, then cover paths through related objects.
      let mut ranked = IndexSet::default();
      ranked.extend(ids.iter().copied().take(3));
      ranked.extend(self.related_fields(request, owners)?);
      ranked.extend(ids);
      ids = ranked.into_iter().collect();
    }
    if single_query && ids.is_empty() && word.len() >= 4 && word.bytes().all(|c| c.is_ascii_alphabetic()) {
      ids = self.keyword_fallback(&word.to_ascii_lowercase(), owners)?;
    }
    if !single_query
      && ids.is_empty()
      && let Some(cache) = query
    {
      ids = self.fallback_fields(request, cache)?;
    }
    Ok(
      ids
        .into_iter()
        .map(|id| self.candidates[id].coordinate.as_str())
        .collect(),
    )
  }

  pub(super) fn alternatives(&self, word: &str, cache: &super::SharedIndex) -> tantivy::Result<Vec<&str>> {
    Ok(
      self
        .variant_fields(word, cache)?
        .into_iter()
        .map(|id| self.candidates[id].coordinate.as_str())
        .collect(),
    )
  }

  // A spelling such as "colour" may occur only inside a field like backgroundColor.
  fn variant_fields(&self, word: &str, cache: &super::SharedIndex) -> tantivy::Result<Vec<usize>> {
    if word.len() < 2 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
      return Ok(vec![]);
    }
    let word = word.to_ascii_lowercase();
    let Some(root) = self.schema.root_operation(apollo_compiler::ast::OperationType::Query) else {
      return Ok(vec![]);
    };
    // Only suggest small sets of literal mentions on a single query-reachable owner.
    let key = format!("-{word}");
    if word.len() >= 6 && self.searcher.doc_freq(&Term::from_field_text(self.verbatim, &key))? > 0 {
      let query = BooleanQuery::intersection(vec![literal(self.verbatim, &key, 1.)]);
      let mask = self.example_mask(cache.example_routes(&self.schema, root));
      let hits = self.top(query, MAX_INTENTS + 1, Some(mask))?;
      let mut owners = hits
        .iter()
        .filter_map(|&id| self.candidates[id].coordinate.split('.').next());
      if hits.len() <= MAX_INTENTS
        && let Some(first) = owners.next()
        && owners.all(|o| o == first)
      {
        return Ok(hits);
      }
    }
    // A short form like "env" can indicate an entire name, including fields on multiple owners.
    for (short, long) in [
      ("bio", "biography"),
      ("err", "error"),
      ("num", "number"),
      ("loc", "location"),
      ("env", "environment"),
      ("ver", "version"),
      ("pos", "position"),
    ] {
      let other = if word == short {
        long
      } else if word == long {
        short
      } else {
        continue;
      };
      let query = BooleanQuery::intersection(vec![literal(self.literal, other, 1.)]);
      let mask = self.example_mask(cache.example_routes(&self.schema, root));
      let matches = self.top(query, MAX_SEARCH_LIMIT, Some(mask))?;
      if !matches.is_empty() {
        return Ok(matches);
      }
    }
    let regional = |word: &str| {
      [
        ("our", "or"),
        ("ourite", "orite"),
        ("tre", "ter"),
        ("ogue", "og"),
        ("ise", "ize"),
        ("iser", "izer"),
        ("isation", "ization"),
        ("grey", "gray"),
        ("licence", "license"),
      ]
      .into_iter()
      .find_map(|(a, b)| {
        word
          .strip_suffix(a)
          .map(|s| format!("{s}{b}"))
          .or_else(|| word.strip_suffix(b).map(|s| format!("{s}{a}")))
      })
    };
    let mut variants = IndexSet::default();
    let mut synonym = false;
    for base in std::iter::once(word.clone()).chain(inflections(&word).filter(|s| s.len() < word.len())) {
      synonym |= alternatives(&base).next().is_some();
      for other in alternatives(&base).map(str::to_owned).chain(regional(&base)) {
        variants.extend(inflections(&other).filter(|s| s.len() > other.len()));
        variants.insert(other);
      }
    }
    if variants.is_empty() {
      return Ok(vec![]);
    }
    let query = BooleanQuery::intersection(vec![
      literal(self.kind, "field", 1.),
      Box::new(TermSetQuery::new(
        variants.iter().map(|s| Term::from_field_text(self.name, s)),
      )),
    ]);
    // A whole field name on the query root is more specific than a token in a compound.
    {
      let root_fields = fields(&self.schema.types[root]).expect("root");
      let mut exact = variants.iter().filter(|name| {
        name.ends_with('s') == word.ends_with('s')
          && root_fields
            .get(name.as_str())
            .is_some_and(|f| !f.directives.has("deprecated"))
      });
      if let Some(name) = exact.next()
        && exact.next().is_none()
      {
        let key = format!("{root}.{name}");
        return Ok(
          self
            .candidates
            .binary_search_by(|hit| hit.coordinate.cmp(&key))
            .ok()
            .into_iter()
            .collect(),
        );
      }
    }
    let owners = cache.example_routes(&self.schema, root);
    let mask = self.example_mask(owners);
    let mut hits = self.top(query, if synonym { MAX_SEARCH_LIMIT } else { 2 }, Some(mask))?;
    if synonym {
      // A whole name is stronger than a common part of a compound.
      hits.sort_by_key(|&id| {
        let (_, name) = self.candidates[id].coordinate.split_once('.').expect("field");
        !variants.contains(&name.to_ascii_lowercase())
      });
    } else if hits.len() != 1 {
      hits.clear();
    }
    Ok(hits)
  }

  fn active(&self, owner: &str, key: &str, owners: &super::paths::Routes) -> bool {
    owners.contains_key(owner)
      && !fields(&self.schema.types[owner]).expect("field owner")[key]
        .directives
        .has("deprecated")
  }

  fn example_mask(&self, owners: &super::paths::Routes) -> Arc<[bool]> {
    self.field_mask(FieldFilter::Examples, |owner, key| self.active(owner, key, owners))
  }

  fn keyword_fallback(&self, word: &str, owners: &Parents<'_>) -> tantivy::Result<Vec<usize>> {
    // A status may be expressed as the absence of an event, e.g. undelivered.
    if let Some(positive) = word.strip_prefix("un")
      && positive.len() >= 5
      && positive.ends_with("ed")
    {
      let hits = self.reachable_fields(positive, owners, MAX_SEARCH_LIMIT)?;
      if hits.iter().any(|&id| {
        let (_, key) = self.candidates[id].coordinate.split_once('.').expect("field");
        split_identifiers(key)
          .split_ascii_whitespace()
          .any(|term| term.eq_ignore_ascii_case(positive))
      }) {
        return Ok(hits);
      }
    }
    // Enum values can identify an output field even if its name gives no clue.
    let values = self.lexical(word, &["enum_value"], None, 8)?;
    if values.is_empty() {
      return Ok(Vec::new());
    }
    let enums = values
      .iter()
      .filter_map(|&i| {
        let (owner, key) = self.candidates[i].coordinate.split_once('.')?;
        let def = self.schema.types[owner].as_enum()?.values.get(key)?;
        (!def.directives.has("deprecated")).then_some(owner)
      })
      .collect::<IndexSet<_>>();
    Ok(
      self
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, hit)| {
          if hit.kind != "field" {
            return false;
          }
          let (owner, key) = hit.coordinate.split_once('.').expect("field");
          if !owners.contains_key(owner) {
            return false;
          }
          let field = &fields(&self.schema.types[owner]).expect("output")[key];
          if field.directives.has("deprecated") {
            return false;
          }
          enums.contains(field.ty.inner_named_type().as_str())
            || field
              .arguments
              .iter()
              .any(|a| !a.directives.has("deprecated") && enums.contains(a.ty.inner_named_type().as_str()))
        })
        .map(|(i, _)| i)
        .take(MAX_SEARCH_LIMIT)
        .collect(),
    )
  }

  fn leaf_field(&self, coordinate: &str) -> bool {
    coordinate.split_once('.').is_some_and(|(owner, key)| {
      self
        .schema
        .type_field(owner, key)
        .is_ok_and(|field| self.schema.types[field.ty.inner_named_type()].is_leaf())
    })
  }

  pub(super) fn example_fields(
    &self,
    terms: &[String],
    cache: &super::SharedIndex,
    owners: &super::paths::Routes,
    hint: Option<&super::paths::InputPath>,
  ) -> tantivy::Result<IndexSet<String>> {
    let requests = terms.iter().cloned().map(SearchRequest::fields).collect();
    let mut keys = IndexSet::default();
    let hits = self.search_many(requests, cache)?;
    let size = hits.len();
    for hit in hits {
      if let Some((ty, name)) = hit.coordinate.split_once('.')
        && self.active(ty, name, owners)
      {
        keys.insert(hit.coordinate);
      }
    }
    // A page of retired or mutation-only hits must not hide a live query match.
    if keys.len() < 3 || keys.len() < size && size == MAX_SEARCH_LIMIT {
      let mask = self.example_mask(owners);
      for phrase in terms {
        let name: String = letters(phrase).collect();
        for id in self.lexical_hits(phrase, &[], None, 3, Some(mask.clone()))? {
          let key = &self.candidates[id].coordinate;
          if keys.len() >= 3 && self.spells(id, &name) && !keys.contains(key) {
            keys.shift_insert(1, key.clone());
          } else {
            keys.insert(key.clone());
          }
        }
      }
    }
    if let Some(path) = hint
      && keys.first() != Some(&path.coordinate)
    {
      keys.shift_insert(1.min(keys.len()), path.coordinate.clone());
    }
    // Include an actual value when the first suggestions would all end at __typename.
    if let Some(i) = keys
      .iter()
      .take(DEFAULT_SEARCH_LIMIT)
      .position(|key| self.leaf_field(key))
      && i >= 3
    {
      keys.move_index(i, 2);
    }
    Ok(keys)
  }

  // Filter before truncating. Mutation-only fields can otherwise hide every matching query.
  fn reachable_fields(&self, phrase: &str, owners: &Parents<'_>, limit: usize) -> tantivy::Result<Vec<usize>> {
    let Some((&root, _)) = owners.first() else {
      return Ok(Vec::new());
    };
    // Each schema has at most three operation roots. Reuse its field membership mask.
    let allowed = self.field_mask(FieldFilter::Reachable(root.to_owned()), |owner, _| {
      owners.contains_key(owner)
    });
    self.lexical_hits(phrase, &[], None, limit, Some(allowed))
  }

  fn field_mask(&self, filter: FieldFilter, accept: impl Fn(&str, &str) -> bool) -> Arc<[bool]> {
    let allowed = |candidate: &Candidate| {
      candidate.kind == "field"
        && candidate
          .coordinate
          .split_once('.')
          .is_some_and(|(owner, key)| accept(owner, key))
    };
    self
      .allowed
      .borrow_mut()
      .entry(filter)
      .or_insert_with(|| self.candidates.iter().map(allowed).collect())
      .clone()
  }

  fn lexical(&self, phrase: &str, kinds: &[&str], owner: Option<&str>, limit: usize) -> tantivy::Result<Vec<usize>> {
    self.lexical_hits(phrase, kinds, owner, limit, None)
  }

  fn lexical_hits(
    &self,
    phrase: &str,
    kinds: &[&str],
    owner: Option<&str>,
    limit: usize,
    allowed: Option<Arc<[bool]>>,
  ) -> tantivy::Result<Vec<usize>> {
    let ids = self.top(self.phrase_query(phrase, kinds, owner)?, limit, allowed.clone())?;
    // Hyphenated words can disappear from the analysis entirely, as in "show my to-do".
    if ids.is_empty() && phrase.contains('-') {
      return self.lexical_hits(&phrase.replace('-', ""), kinds, owner, limit, allowed);
    }
    // Wait for the filtered result. A mutation named lineItem must not hide a reachable lineItems.
    if !ids.is_empty()
      || !(kinds.is_empty() || kinds == ["field"])
      || !phrase.bytes().all(|b| b.is_ascii_alphanumeric())
    {
      return Ok(ids);
    }
    // A spelling can belong only to an input, an argument or another operation.
    // Stop at the first spelling that has matching output fields in this scope.
    let fields = |names| {
      let (field, value) = owner.map_or((self.kind, "field"), |ty| (self.owner, ty));
      let query = BooleanQuery::intersection(vec![literal(field, value, 1.0), Box::new(BooleanQuery::union(names))]);
      self.top(query, limit, allowed.clone())
    };
    // The global spelling check in phrase_query can see a word only outside
    // this scope, including built-in arguments such as @specifiedBy(url:).
    let aliases: Vec<_> = alternatives(phrase).map(|w| literal(self.folded, w, 1.0)).collect();
    if !aliases.is_empty() {
      let matches = fields(aliases)?;
      if !matches.is_empty() {
        return Ok(matches);
      }
    }
    if phrase.len() < 3 {
      return Ok(ids);
    }
    // Try common plural endings directly. Stemming can conflate fileAuthor and fileAuthorization.
    let word = phrase.to_ascii_lowercase();
    if owner.is_none() {
      let mut names = Vec::new();
      for name in inflections(&word) {
        if self.searcher.doc_freq(&Term::from_field_text(self.folded, &name))? > 0 {
          names.push(literal(self.folded, &name, 1.0));
        }
      }
      if !names.is_empty() {
        let matches = fields(names)?;
        if !matches.is_empty() {
          return Ok(matches);
        }
      }
    }
    // Recover a missing dot. A known owner gives the sole split, otherwise cap dictionary probes.
    let splits = owner.map_or(1..=64, |name| {
      let n = fold(name).len();
      n..=n
    });
    let mut coordinates = Vec::new();
    for i in splits.take_while(|&i| i < word.len()) {
      let (owner, field) = word.split_at(i);
      let coordinate = format!("{owner}.{field}");
      if self
        .searcher
        .doc_freq(&Term::from_field_text(self.folded, &coordinate))?
        > 0
      {
        coordinates.push(literal(self.folded, &coordinate, 1.0));
      }
    }
    if !coordinates.is_empty() {
      let matches = fields(coordinates)?;
      if !matches.is_empty() {
        return Ok(matches);
      }
    }
    if (1..=3).contains(&self.searcher.doc_freq(&Term::from_field_text(self.verbatim, &word))?) {
      return fields(vec![literal(self.verbatim, &word, 1.0)]);
    }
    Ok(ids)
  }

  fn top(&self, query: BooleanQuery, limit: usize, allowed: Option<Arc<[bool]>>) -> tantivy::Result<Vec<usize>> {
    let top = TopDocs::with_limit(limit).order_by((
      (SortBySimilarityScore, Order::Desc),
      (SortByStaticFastValue::<u64>::for_field(ID_FIELD), Order::Asc),
    ));
    let hits = if let Some(allowed) = allowed {
      self.searcher.search(
        &query,
        &FilterCollector::new(ID_FIELD.to_owned(), move |id: u64| allowed[id as usize], top),
      )?
    } else {
      self.searcher.search(&query, &top)?
    };
    hits
      .into_iter()
      .map(|((_, id), _)| {
        id.map(|id| id as usize)
          .ok_or_else(|| TantivyError::InternalError("missing schema coordinate ID".into()))
      })
      .collect()
  }

  // A personal clue can name the current account. Never replace a literal identifier.
  fn viewer(&self, word: &str) -> tantivy::Result<Option<String>> {
    let lower = word.to_ascii_lowercase();
    if !refers_to_viewer(&lower)
      || self.searcher.doc_freq(&Term::from_field_text(self.literal, word))? > 0
      || (lower != word && self.searcher.doc_freq(&Term::from_field_text(self.folded, &lower))? > 0)
    {
      return Ok(None);
    }
    let Some(root) = self.schema.root_operation(apollo_compiler::ast::OperationType::Query) else {
      return Ok(None);
    };
    Ok(VIEWER_FIELDS.into_iter().find_map(|name| {
      let field = self.schema.type_field(root, name).ok()?;
      let account = field.ty.inner_named_type();
      let ty = split_identifiers(account);
      let human = ty.rsplit([' ', '_']).next().is_some_and(|part| {
        matches!(
          part.to_ascii_lowercase().as_str(),
          "user"
            | "human"
            | "person"
            | "profile"
            | "member"
            | "actor"
            | "account"
            | "identity"
            | "customer"
            | "principal"
        )
      });
      (!field.directives.has("deprecated")
        && !field.ty.is_list()
        && !self.schema.types[account].is_leaf()
        && human
        && !field.arguments.iter().any(|a| a.is_required()))
      .then(|| format!("{root}.{name}"))
    }))
  }

  fn phrase_query(&self, phrase: &str, kinds: &[&str], owner: Option<&str>) -> tantivy::Result<BooleanQuery> {
    let mut clauses: Vec<Box<dyn Query>> = Vec::new();
    // Literal coordinates and names take priority when distinct identifiers collapse to the same spelling.
    // An agent may separate an owner and field with a space instead of a dot.
    if let Some(coordinate) = lookup_key(phrase) {
      clauses.push(literal(self.exact, &coordinate, 1_000.0));
      clauses.push(literal(self.literal, phrase, 500.0));
      // Keep "job id" on Job.id when many joined jobId fields score highly on both words.
      let boost = if phrase.contains(char::is_whitespace) {
        500.0
      } else {
        250.0
      };
      clauses.push(literal(self.folded, &fold(&coordinate), boost));
    }
    if let Some((first, second)) = word_pair(phrase) {
      clauses.push(literal(self.folded, &fold(&format!("{first}{second}")), 200.0));
      for word in alternatives(second) {
        clauses.push(literal(self.folded, &fold(&format!("{first}.{word}")), 125.0));
      }
    } else if !phrase.contains(char::is_whitespace) {
      let lower = phrase.to_ascii_lowercase();
      // Within one owner, keep direct inflections ahead of incidental stem matches.
      if owner.is_some() {
        let word = fold(phrase);
        if word.len() >= 3 && word.bytes().all(|b| b.is_ascii_alphanumeric()) {
          clauses.extend(inflections(&word).map(|n| literal(self.folded, &n, 45.0)));
        }
      }
      // Prefer a query entry point over similarly named fields on payloads.
      if (kinds.is_empty() || kinds == ["field"])
        && owner.is_none()
        && !phrase.contains('.')
        && let Some(root) = self.schema.root_operation(apollo_compiler::ast::OperationType::Query)
      {
        clauses.push(literal(self.folded, &fold(&format!("{root}.{phrase}")), 80.0));
        if lower.ends_with('s') && self.searcher.doc_freq(&Term::from_field_text(self.literal, phrase))? == 0 {
          clauses.push(literal(self.verbatim, &format!("+{lower}"), 45.0));
        }
        let mut analyzer = self.searcher.index().tokenizer_for_field(self.context)?;
        let parts = graph::tokens(&mut analyzer, phrase);
        if let [term] = parts.as_slice() {
          let entry =
            BooleanQuery::intersection(vec![literal(self.owner, root, 1.0), literal(self.context, term, 1.0)]);
          clauses.push(Box::new(ConstScoreQuery::new(Box::new(entry), 12.0)));
        }
      }
      if owner.is_none()
        && let Some(field) = self.viewer(phrase)?
      {
        clauses.push(literal(self.exact, &field, 100.));
      }
      let mut related = alternatives(&lower).peekable();
      if related.peek().is_some() && self.searcher.doc_freq(&Term::from_field_text(self.name, &lower))? == 0 {
        clauses.extend(related.map(|word| literal(self.folded, word, 55.0)));
      }
      // A nested collection can be named for its relationship, as in Folder.children.
      if let Some(noun) = lower.strip_prefix("sub").filter(|s| s.len() >= 4) {
        let mut terms = Vec::new();
        self
          .searcher
          .index()
          .tokenizer_for_field(self.context)?
          .token_stream(noun)
          .process(&mut |t| terms.push(Term::from_field_text(self.context, &t.text)));
        let children =
          ["child", "children", "nested", "descendant", "sub"].map(|t| Term::from_field_text(self.name, t));
        let nested = BooleanQuery::intersection(vec![
          Box::new(TermSetQuery::new(terms)),
          Box::new(TermSetQuery::new(children)),
        ]);
        clauses.push(Box::new(ConstScoreQuery::new(Box::new(nested), 45.0)));
      }
    }
    let text = split_identifiers(phrase);
    for (field, boost) in [(self.name, 8.0), (self.context, 3.0), (self.description, 1.0)] {
      let mut analyzer = self.searcher.index().tokenizer_for_field(field)?;
      let mut terms = IndexSet::default();
      analyzer.token_stream(&text).process(&mut |token| {
        terms.insert(Term::from_field_text(field, &token.text));
      });
      let query = BooleanQuery::new_multiterms_query(terms.into_iter().collect());
      clauses.push(Box::new(BoostQuery::new(Box::new(query), boost)));
    }
    let query = BooleanQuery::union(clauses);
    let filter: Option<Box<dyn Query>> = if let Some(owner) = owner {
      Some(Box::new(TermQuery::new(
        Term::from_field_text(self.owner, owner),
        IndexRecordOption::Basic,
      )))
    } else if !kinds.is_empty() {
      Some(Box::new(TermSetQuery::new(
        kinds.iter().map(|k| Term::from_field_text(self.kind, k)),
      )))
    } else {
      None
    };
    match filter {
      Some(filter) => Ok(BooleanQuery::intersection(vec![Box::new(query), filter])),
      None => Ok(query),
    }
  }
}

// Only suggest fields named after their record, including lists and paginated collections.
fn record_name<'a>(schema: &'a Schema, entry: &coordinates::Entry<'a>) -> Option<(&'a str, bool)> {
  if !entry.name.bytes().all(|b| b.is_ascii_alphabetic()) {
    return None;
  }
  if matches!(entry.candidate.kind, "object" | "interface") {
    return Some((entry.name, true));
  }
  let field = &fields(&schema.types[entry.owner?])?[entry.name];
  let returned = field.ty.inner_named_type().as_str();
  if schema.types[returned].is_leaf() || field.directives.has("deprecated") {
    return None;
  }
  let name = connection(schema, returned).map_or(returned, |page| page.item);
  if name.eq_ignore_ascii_case(entry.name) {
    return Some((name, false));
  }
  inflections(&entry.name.to_ascii_lowercase())
    .any(|n| name.eq_ignore_ascii_case(&n))
    .then_some((name, true))
}

/// Reciprocal rank fusion with offset one. Ties keep the first hit in round-robin order.
pub(super) fn fuse<T: Copy + Eq + Hash>(lists: &[Vec<T>]) -> impl Iterator<Item = T> {
  let mut scores = IndexMap::<T, f64>::default();
  for rank in 0..lists.iter().map(Vec::len).max().unwrap_or_default() {
    for &id in lists.iter().filter_map(|list| list.get(rank)) {
      *scores.entry(id).or_default() += 1.0 / (rank + 2) as f64;
    }
  }
  scores.sort_by(|_, a, _, b| b.total_cmp(a));
  scores.into_keys()
}

fn literal(field: Field, text: &str, boost: f32) -> Box<dyn Query> {
  let q = TermQuery::new(Term::from_field_text(field, text), IndexRecordOption::Basic);
  Box::new(ConstScoreQuery::new(Box::new(q), boost))
}

fn inflections(word: &str) -> impl Iterator<Item = String> {
  [("", "s"), ("y", "ies"), ("", "es")]
    .into_iter()
    .filter_map(move |(singular, plural)| {
      word
        .strip_suffix(plural)
        .map(|base| format!("{base}{singular}"))
        .or_else(|| word.strip_suffix(singular).map(|base| format!("{base}{plural}")))
    })
}

// Only expand isolated words. Keep these clues weaker than any literal or folded match.
fn alternatives(word: &str) -> impl Iterator<Item = &'static str> {
  const GROUPS: &[&str] = &[
    "child children",
    "person people",
    "man men",
    "woman women",
    "analysis analyses",
    "index indices",
    "matrix matrices",
    "vertex vertices",
    "criterion criteria",
    "mouse mice",
    "id identifier",
    "url link href",
    "org organization organisation",
    "config configuration",
    "admin administrator",
    "phone telephone",
    "picture photo image",
    "author creator",
    "status state",
    "kind type",
    "due deadline",
    "duration length runtime",
    "permission access privilege",
    "ticket issue case",
    "quantity qty",
    "document doc",
    "price cost",
    "notification alert",
    "customer client",
    "purchase buy",
    "update modified",
    "location place",
    "end finish",
    "start begin",
  ];
  GROUPS
    .iter()
    .find(|line| line.split_ascii_whitespace().any(|w| word.eq_ignore_ascii_case(w)))
    .into_iter()
    .flat_map(|line| line.split_ascii_whitespace())
    .filter(move |a| !a.eq_ignore_ascii_case(word))
}

fn letters(text: &str) -> impl Iterator<Item = char> {
  text
    .chars()
    .filter(|c| c.is_alphanumeric())
    .map(|c| c.to_ascii_lowercase())
}

pub(super) fn word_pair(phrase: &str) -> Option<(&str, &str)> {
  let mut words = phrase.split_whitespace();
  let pair = (words.next()?, words.next()?);
  words.next().is_none().then_some(pair)
}

fn lookup_key(phrase: &str) -> Option<std::borrow::Cow<'_, str>> {
  let mut words = phrase.split_whitespace();
  let owner = words.next()?;
  match (words.next(), words.next()) {
    (None, _) => Some(phrase.into()),
    (Some(field), None) => Some(format!("{owner}.{field}").into()),
    _ => None,
  }
}

// Agents often flatten a compound name like deliveryDate or DELIVERY_DATE to deliverydate.
fn fold(text: &str) -> String {
  text
    .chars()
    .filter(|c| !matches!(c, '_' | '-'))
    .map(|c| c.to_ascii_lowercase())
    .collect()
}

// Leave punctuation, lowercasing and stemming to the same analyzer on both sides.
pub(super) fn split_identifiers(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars().peekable();
  let mut prev = ' ';
  while let Some(ch) = chars.next() {
    if ch.is_uppercase()
      && prev.is_alphanumeric()
      && (!prev.is_uppercase() || chars.peek().is_some_and(|c| c.is_lowercase()))
    {
      out.push(' ');
    }
    out.push(ch);
    prev = ch;
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use apollo_compiler::Schema;

  fn search(sdl: &str, query: &str, kind: &'static str, limit: usize) -> Vec<Candidate> {
    let schema = Schema::parse_and_validate(sdl, "test.graphql").unwrap();
    let index = SearchIndex::build(Rc::new(schema)).unwrap();
    index
      .search_many(
        vec![SearchRequest {
          query: query.into(),
          kinds: vec![kind],
          owner: None,
          fuzzy: false,
          limit,
        }],
        &Default::default(),
      )
      .unwrap()
  }

  #[test]
  fn mixed_search_keeps_spaced_names_and_interleaves_related_hits() {
    let sdl = "type Query { listings(filter: ListingFilter): [Listing] }
               input ListingFilter { sortByPrice: Boolean }
               type Listing { askingPrice: Int currency: String condition: Condition }
               enum Condition { NEW ALMOST_NEW }";
    let schema = Schema::parse_and_validate(sdl, "test.graphql").unwrap();
    let index = SearchIndex::build(Rc::new(schema)).unwrap();
    let find = |query: &str, limit| {
      let request = SearchRequest {
        query: query.to_owned(),
        kinds: vec![],
        owner: None,
        fuzzy: false,
        limit,
      };
      index
        .search_many(vec![request], &Default::default())
        .unwrap()
        .into_iter()
        .map(|hit| hit.coordinate)
        .collect::<Vec<_>>()
    };
    for (phrase, coord) in [
      ("sort by price", "ListingFilter.sortByPrice"),
      ("almost new", "Condition.ALMOST_NEW"),
      ("listing asking price", "Listing.askingPrice"),
    ] {
      assert_eq!(find(phrase, 1), [coord]);
    }
    let hits = find("listing price", 10);
    assert_eq!(find("listing price", 2), hits[..2]);
    assert_eq!(hits[..2], ["Listing.askingPrice", "Listing"]);
    assert!(hits.iter().any(|x| x == "ListingFilter.sortByPrice"));
    assert_eq!(hits.iter().collect::<IndexSet<_>>().len(), hits.len());
    assert!(find("zzzz xxyyz", 5).is_empty());
  }

  #[test]
  fn filters_before_truncation_and_breaks_ties_by_coordinate() {
    let fields = (0..120)
      .map(|i| format!("record_{i}: String"))
      .collect::<Vec<_>>()
      .join(" ");
    let sdl = format!(r#"type Query {{ {fields} }} "Records" scalar Zebra "Records" scalar Alpha"#);
    let hits = search(&sdl, "record", "scalar", 1);
    assert_eq!(hits[0].coordinate, "Alpha");
  }

  #[test]
  fn folded_names_never_displace_literal_fields() {
    let sdl = "type Query { billingCode: ID billingcode: String billing_code: Int ledger: Ledger }
               type Ledger { billingCode: String }";
    for key in ["billingCode", "billingcode", "billing_code"] {
      assert_eq!(
        search(sdl, key, "field", 1)[0].coordinate.split_once('.').unwrap().1,
        key
      );
    }
    assert_eq!(
      search(sdl, "LEDGER.BILLINGCODE", "field", 1)[0].coordinate,
      "Ledger.billingCode"
    );
  }

  #[test]
  fn a_named_root_wins_over_a_payload_but_not_an_exact_type() {
    let schema = Schema::parse_and_validate(
      "type Query { account: Account } type Account { account: ID }",
      "test.graphql",
    )
    .unwrap();
    let index = SearchIndex::build(Rc::new(schema)).unwrap();
    for (query, expected) in [
      ("account", "Query.account"),
      ("Account", "Account"),
      ("Account.account", "Account.account"),
    ] {
      let req = SearchRequest {
        query: query.into(),
        kinds: vec![],
        owner: None,
        fuzzy: false,
        limit: 1,
      };
      assert_eq!(
        index.search_many(vec![req], &Default::default()).unwrap()[0].coordinate,
        expected
      );
    }
  }

  #[test]
  fn prefers_the_requested_name_over_its_stem() {
    let hits = search("type Query { item: String items: [String] }", "items", "field", 2);
    assert_eq!(hits[0].coordinate, "Query.items");
    assert_eq!(hits[1].coordinate, "Query.item");
  }

  #[test]
  fn splits_acronyms_and_camel_case_before_analysis() {
    assert_eq!(
      split_identifiers("getURL HTTPServer HTML5Parser"),
      "get URL HTTP Server HTML5 Parser"
    );
  }
}
