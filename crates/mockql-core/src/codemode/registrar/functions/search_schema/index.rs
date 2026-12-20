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

use super::super::shortest_path::Parents;
use super::coordinates::{self, Candidate};
use super::request::SearchRequest;
use apollo_compiler::collections::IndexSet;
use apollo_compiler::{Schema, validation::Valid};
use std::cell::OnceCell;
use std::rc::Rc;
use tantivy::collector::TopDocs;
use tantivy::collector::sort_key::{SortBySimilarityScore, SortByStaticFastValue};
use tantivy::query::{BooleanQuery, BoostQuery, Query, TermQuery, TermSetQuery};
use tantivy::schema::{FAST, Field, IndexRecordOption, STRING, TextFieldIndexing, TextOptions};
use tantivy::{Order, Searcher, TantivyError, Term, doc};

const WRITER_MEMORY_BYTES: usize = 16_000_000;
const ID_FIELD: &str = "id";

// Named by `SharedIndex`; fields and methods stay private to `search_schema`.
pub(in super::super) struct SearchIndex {
  schema: Rc<Valid<Schema>>,
  graph: OnceCell<graph::Graph>,
  searcher: Searcher,
  candidates: Vec<Candidate>,
  kind: Field,
  owner: Field,
  exact: Field,
  name: Field,
  context: Field,
  description: Field,
}

impl SearchIndex {
  pub(super) fn build(schema: Rc<Valid<Schema>>) -> tantivy::Result<Self> {
    let mut entries = coordinates::collect(&schema);
    let mut builder = tantivy::schema::Schema::builder();
    let id = builder.add_u64_field(ID_FIELD, FAST);
    let kind = builder.add_text_field("kind", STRING);
    let owner = builder.add_text_field("owner", STRING);
    let exact = builder.add_text_field("coordinate", STRING);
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
    let index = tantivy::Index::create_in_ram(builder.build());
    let mut writer = index.writer_with_num_threads(1, WRITER_MEMORY_BYTES)?;

    // Lexical IDs break score ties independently of schema order and segment merges.
    entries.sort_unstable_by(|a, b| a.candidate.coordinate.cmp(&b.candidate.coordinate));
    let mut candidates = Vec::with_capacity(entries.len());
    for entry in entries {
      let mut document = doc!(
        id => candidates.len() as u64,
        kind => entry.candidate.kind,
        exact => entry.candidate.coordinate.as_str(),
        name => split_identifiers(entry.name),
        context => split_identifiers(&entry.candidate.coordinate),
      );
      if let Some(entry_owner) = entry.owner {
        document.add_text(owner, entry_owner);
      }
      if !entry.related_names.is_empty() {
        document.add_text(context, split_identifiers(&entry.related_names.join(" ")));
      }
      if let Some(desc) = entry.description {
        document.add_text(description, split_identifiers(desc));
      }
      writer.add_document(document)?;
      candidates.push(entry.candidate);
    }
    writer.commit()?;
    Ok(Self {
      schema,
      graph: OnceCell::new(),
      searcher: index.reader()?.searcher(),
      candidates,
      kind,
      owner,
      exact,
      name,
      context,
      description,
    })
  }

  pub(super) fn search(&self, request: &SearchRequest) -> tantivy::Result<Vec<Candidate>> {
    let ids = match self.discover(request)? {
      Some(ids) => ids,
      None => self.lexical(&request.query, &request.kinds, request.owner.as_deref(), request.limit)?,
    };
    Ok(ids.into_iter().map(|id| self.candidates[id].clone()).collect())
  }

  pub(super) fn slice_fields(&self, request: &SearchRequest, owners: &Parents<'_>) -> tantivy::Result<Vec<Candidate>> {
    let mut hits = self.search(request)?;
    let capped = hits.len() == request.limit;
    hits.retain(|hit| {
      hit
        .coordinate
        .split_once('.')
        .is_some_and(|(owner, _)| owners.contains_key(owner))
    });
    // Common names can fill the global top 50 with fields from a different operation root.
    if capped && hits.len() < request.limit {
      let query = self.phrase_query(&request.query, &request.kinds, None)?;
      let allowed = TermSetQuery::new(owners.keys().map(|owner| Term::from_field_text(self.owner, owner)));
      let scoped = BooleanQuery::intersection(vec![Box::new(query), Box::new(allowed)]);
      for id in self.top(scoped, request.limit)? {
        let candidate = &self.candidates[id];
        if !hits.iter().any(|hit| hit.coordinate == candidate.coordinate) {
          hits.push(candidate.clone());
          if hits.len() == request.limit {
            break;
          }
        }
      }
    }
    Ok(hits)
  }

  fn lexical(&self, phrase: &str, kinds: &[&str], owner: Option<&str>, limit: usize) -> tantivy::Result<Vec<usize>> {
    self.top(self.phrase_query(phrase, kinds, owner)?, limit)
  }

  fn top(&self, query: BooleanQuery, limit: usize) -> tantivy::Result<Vec<usize>> {
    let top = TopDocs::with_limit(limit).order_by((
      (SortBySimilarityScore, Order::Desc),
      (SortByStaticFastValue::<u64>::for_field(ID_FIELD), Order::Asc),
    ));
    self
      .searcher
      .search(&query, &top)?
      .into_iter()
      .map(|((_, id), _)| {
        id.map(|id| id as usize)
          .ok_or_else(|| TantivyError::InternalError("missing schema coordinate ID".into()))
      })
      .collect()
  }

  fn phrase_query(&self, phrase: &str, kinds: &[&str], owner: Option<&str>) -> tantivy::Result<BooleanQuery> {
    let exact = TermQuery::new(Term::from_field_text(self.exact, phrase), IndexRecordOption::Basic);
    let mut clauses: Vec<Box<dyn Query>> = vec![Box::new(BoostQuery::new(Box::new(exact), 100.0))];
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

// Leave punctuation, lowercasing and stemming to the same analyzer on both sides.
fn split_identifiers(text: &str) -> String {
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
      .search(&SearchRequest {
        query: query.into(),
        kinds: vec![kind],
        owner: None,
        limit,
      })
      .unwrap()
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
