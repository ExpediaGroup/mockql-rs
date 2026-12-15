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

//! Index coordinates in memory. Combine per-phrase BM25 rankings by reciprocal rank.

mod graph;

use super::coordinates::{self, Candidate};
use super::request::SearchRequest;
use apollo_compiler::collections::{HashMap, IndexSet};
use apollo_compiler::{Schema, validation::Valid};
use std::cell::OnceCell;
use std::rc::Rc;
use tantivy::collector::TopDocs;
use tantivy::collector::sort_key::{SortBySimilarityScore, SortByStaticFastValue};
use tantivy::query::{BooleanQuery, BoostQuery, Query, TermQuery, TermSetQuery};
use tantivy::schema::{FAST, Field, IndexRecordOption, STRING, TextFieldIndexing, TextOptions};
use tantivy::{Order, Searcher, TantivyError, Term, doc};

// Keep more matches than the result limit so agreement across phrases can change the order.
const CANDIDATES_PER_PHRASE: usize = 100;
const WRITER_MEMORY_BYTES: usize = 16_000_000;
const ID_FIELD: &str = "id";

pub(super) struct SearchIndex {
  schema: Rc<Valid<Schema>>,
  graph: OnceCell<graph::Graph>,
  searcher: Searcher,
  candidates: Vec<Candidate>,
  kind: Field,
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
      exact,
      name,
      context,
      description,
    })
  }

  pub(super) fn search(&self, request: &SearchRequest) -> tantivy::Result<Vec<Candidate>> {
    let ids = match self.discover(request)? {
      Some(ids) => ids,
      None => self.lexical(&request.phrases, &request.kinds, request.limit)?,
    };
    Ok(ids.into_iter().map(|id| self.candidates[id].clone()).collect())
  }

  fn lexical(&self, phrases: &[String], kinds: &[&str], limit: usize) -> tantivy::Result<Vec<usize>> {
    let top = TopDocs::with_limit(CANDIDATES_PER_PHRASE).order_by((
      (SortBySimilarityScore, Order::Desc),
      (SortByStaticFastValue::<u64>::for_field(ID_FIELD), Order::Asc),
    ));
    let mut scores = HashMap::default();
    for phrase in phrases {
      let query = self.phrase_query(phrase, kinds)?;
      let ranked = self.searcher.search(&query, &top)?;
      for (position, ((_, id), _)) in ranked.into_iter().enumerate() {
        let id = id.ok_or_else(|| TantivyError::InternalError("missing schema coordinate ID".into()))?;
        // BM25 scores are not comparable across phrases. Ranks start at one.
        *scores.entry(id as usize).or_insert(0.0) += 1.0 / (position + 1) as f64;
      }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_unstable_by(|(id_a, score_a), (id_b, score_b)| score_b.total_cmp(score_a).then_with(|| id_a.cmp(id_b)));
    Ok(ranked.into_iter().take(limit).map(|(id, _)| id).collect())
  }

  fn phrase_query(&self, phrase: &str, kinds: &[&str]) -> tantivy::Result<BooleanQuery> {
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
    if kinds.is_empty() {
      return Ok(query);
    }
    let filter = TermSetQuery::new(kinds.iter().map(|k| Term::from_field_text(self.kind, k)));
    Ok(BooleanQuery::intersection(vec![Box::new(query), Box::new(filter)]))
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

  fn search(sdl: &str, phrases: &[&str], kind: &'static str, limit: usize) -> Vec<Candidate> {
    let schema = Schema::parse_and_validate(sdl, "test.graphql").unwrap();
    let index = SearchIndex::build(Rc::new(schema)).unwrap();
    index
      .search(&SearchRequest {
        phrases: phrases.iter().map(|s| s.to_string()).collect(),
        kinds: vec![kind],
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
    let hits = search(&sdl, &["record"], "scalar", 1);
    assert_eq!(hits[0].coordinate, "Alpha");
  }

  #[test]
  fn prefers_the_requested_name_over_its_stem() {
    let hits = search("type Query { item: String items: [String] }", &["items"], "field", 2);
    assert_eq!(hits[0].coordinate, "Query.items");
    assert_eq!(hits[1].coordinate, "Query.item");
  }

  #[test]
  fn fuses_independent_rankings_before_applying_limit() {
    let sdl = "type Query { server: String region: String HTTPServerRegions: String }";
    let hits = search(sdl, &["servers", "region"], "field", 1);
    assert_eq!(hits[0].coordinate, "Query.HTTPServerRegions");
  }

  #[test]
  fn splits_acronyms_and_camel_case_before_analysis() {
    assert_eq!(
      split_identifiers("getURL HTTPServer HTML5Parser"),
      "get URL HTTP Server HTML5 Parser"
    );
  }
}
