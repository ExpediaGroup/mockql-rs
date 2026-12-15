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

//! Rerank a single discovery question using the schema's output graph.

use super::{SearchIndex, SearchRequest, split_identifiers};
use crate::codemode::registrar::{MAX_SEARCH_LIMIT, functions::get_fields::fields};
use apollo_compiler::ast::OperationType;
use apollo_compiler::collections::{HashMap, HashSet, IndexSet};
use apollo_compiler::schema::ExtendedType;
use tantivy::tokenizer::TextAnalyzer;

#[cfg(test)]
mod tests;

// Keep the retrieval horizon independent of the requested prefix.
const BUDGET: usize = 50;
const _: () = assert!(BUDGET >= MAX_SEARCH_LIMIT);
const STOP: &str =
  "a all the which are and or for of have i is in on to at with from what how show by list first me their this do get";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
  Fields,
  Objects,
  Interfaces,
  Both,
}

impl Space {
  fn for_request(request: &SearchRequest) -> Option<Self> {
    let [question] = request.phrases.as_slice() else {
      return None;
    };
    question.split_whitespace().nth(1)?;
    match request.kinds.as_slice() {
      ["field"] => Some(Self::Fields),
      ["object"] => Some(Self::Objects),
      ["interface"] => Some(Self::Interfaces),
      ["object", "interface"] | ["interface", "object"] => Some(Self::Both),
      _ => None,
    }
  }

  fn types(self) -> &'static [&'static str] {
    match self {
      Self::Fields | Self::Both => &["object", "interface"],
      Self::Objects => &["object"],
      Self::Interfaces => &["interface"],
    }
  }
}

// IDs refer to the same coordinate-sorted candidate table as Tantivy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct TypeId(usize);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
struct FieldId(usize);

#[derive(Clone, Copy)]
enum Output {
  Leaf { prior: f64 },
  Composite(TypeId),
  Union,
}

struct Member {
  id: FieldId,
  tokens: Vec<String>,
  output: Output,
}

struct Parent {
  tokens: Vec<String>,
  members: Vec<Member>,
  root: bool,
  factor: f64,
}

pub(super) struct Graph {
  parents: HashMap<TypeId, Parent>,
  owners: HashMap<FieldId, TypeId>,
  connections: HashMap<TypeId, Output>,
}

fn tokens(analyzer: &mut TextAnalyzer, text: &str) -> Vec<String> {
  let mut words = Vec::new();
  analyzer
    .token_stream(&split_identifiers(text))
    .process(&mut |token| words.push(token.text.clone()));
  words
}

struct Question {
  words: Vec<String>,
  terms: HashSet<String>,
}

impl Question {
  fn new(analyzer: &mut TextAnalyzer, text: &str) -> Option<Self> {
    let words = tokens(analyzer, text);
    let mut terms: HashSet<_> = words.iter().cloned().collect();
    for stop in tokens(analyzer, STOP) {
      terms.remove(&stop);
    }
    (!terms.is_empty()).then_some(Self { words, terms })
  }

  fn relevance(&self, name: &[String]) -> f64 {
    let shared = name
      .iter()
      .enumerate()
      .filter(|(i, w)| self.terms.contains(*w) && !name[..*i].contains(w))
      .count();
    if shared == 0 {
      return 0.0;
    }
    let phrase = (2..=6).contains(&name.len()) && self.words.windows(name.len()).any(|w| w == name);
    (shared as f64 / name.len() as f64).powf(1.5) * (1.0 + 0.23 * (shared - 1) as f64 + if phrase { 0.4 } else { 0.0 })
  }
}

impl SearchIndex {
  pub(super) fn discover(&self, request: &SearchRequest) -> tantivy::Result<Option<Vec<usize>>> {
    let Some(space) = Space::for_request(request) else {
      return Ok(None);
    };
    let mut analyzer = self.searcher.index().tokenizer_for_field(self.context)?;
    let Some(q) = Question::new(&mut analyzer, &request.phrases[0]) else {
      return Ok(None);
    };
    let field_hits = self.lexical(&request.phrases, &["field"], BUDGET)?;
    let type_hits = self.lexical(&request.phrases, space.types(), BUDGET)?;
    if field_hits.is_empty() && type_hits.is_empty() {
      return Ok(None);
    }
    let graph = self.graph.get_or_init(|| Graph::build(self, &mut analyzer));
    let direct: HashMap<_, _> = field_hits
      .iter()
      .enumerate()
      .map(|(rank, &id)| (FieldId(id), 1.7 / (1.0 + 0.12 * rank as f64)))
      .collect();
    let parents = graph.rank_types(&q, &direct, &type_hits);
    let ids = if space == Space::Fields {
      let ranked = graph.rank_fields(&q, direct, &parents);
      // Protect strong lexical hits from being crowded out by a high-ranked parent.
      let mut ids = IndexSet::default();
      ids.extend(ranked.iter().take(8).copied());
      ids.extend(field_hits.into_iter().take(2));
      ids.extend(ranked.into_iter().skip(8).take(request.limit));
      ids.into_iter().take(request.limit).collect()
    } else {
      parents
        .into_iter()
        .map(|(id, _)| id.0)
        .filter(|&id| space.types().contains(&self.candidates[id].kind))
        .take(request.limit)
        .collect()
    };
    Ok(Some(ids))
  }
}

impl Graph {
  fn build(index: &SearchIndex, analyzer: &mut TextAnalyzer) -> Self {
    let schema = &index.schema;
    let ids: HashMap<_, _> = index
      .candidates
      .iter()
      .enumerate()
      .map(|(i, c)| (c.coordinate.as_str(), i))
      .collect();
    let parents_by_name = schema
      .types
      .iter()
      .filter(|(n, _)| !n.starts_with("__"))
      .filter_map(|(name, ty)| fields(ty).map(|members| (name.as_str(), members)));
    let mut wrappers = HashSet::default();
    let mut connections = HashMap::default();
    for (name, members) in parents_by_name.clone() {
      if members.contains_key("pageInfo")
        && let Some(edges) = members.get("edges")
        && edges.ty.is_list()
        && let Some(edge) = schema.types.get(edges.ty.inner_named_type()).and_then(fields)
        && let Some(node) = edge.get("node")
      {
        let connection = TypeId(ids[name]);
        wrappers.insert(connection);
        wrappers.insert(TypeId(ids[edges.ty.inner_named_type().as_str()]));
        connections.insert(connection, node.ty.inner_named_type().as_str());
      }
    }
    let roots = [
      OperationType::Query,
      OperationType::Mutation,
      OperationType::Subscription,
    ]
    .map(|op| schema.root_operation(op).map(|n| n.as_str()));
    let mut counts = HashMap::<&str, usize>::default();
    for (name, members) in parents_by_name.clone() {
      if !wrappers.contains(&TypeId(ids[name])) {
        for (key, field) in members {
          if matches!(
            schema.types[field.ty.inner_named_type()],
            ExtendedType::Scalar(_) | ExtendedType::Enum(_)
          ) {
            *counts.entry(key.as_str()).or_default() += 1;
          }
        }
      }
    }
    let output = |name: &str, key: &str| match &schema.types[name] {
      ExtendedType::Object(_) | ExtendedType::Interface(_) => Output::Composite(TypeId(ids[name])),
      ExtendedType::Union(_) => Output::Union,
      ExtendedType::Scalar(_) | ExtendedType::Enum(_) => {
        let count = counts.get(key).copied().unwrap_or(1);
        Output::Leaf {
          prior: (0.25 * (count as f64).log2()).min(0.4),
        }
      }
      ExtendedType::InputObject(_) => unreachable!("validated output field cannot return an input object"),
    };
    let connections = connections
      .into_iter()
      .map(|(id, name)| (id, output(name, "node")))
      .collect();
    let mut owners = HashMap::default();
    let mut parents = HashMap::default();
    for (name, fields) in parents_by_name {
      let parent = TypeId(ids[name]);
      let wrapper = wrappers.contains(&parent);
      let mut members = Vec::with_capacity(fields.len());
      for (key, field) in fields {
        let id = FieldId(ids[format!("{name}.{key}").as_str()]);
        owners.insert(id, parent);
        members.push(Member {
          id,
          tokens: tokens(analyzer, key),
          output: output(field.ty.inner_named_type(), key),
        });
      }
      parents.insert(
        parent,
        Parent {
          tokens: tokens(analyzer, name),
          members,
          root: roots.contains(&Some(name)),
          factor: if wrapper { 0.25 } else { 1.0 },
        },
      );
    }
    Self {
      parents,
      owners,
      connections,
    }
  }

  fn rank_types(&self, q: &Question, direct: &HashMap<FieldId, f64>, hits: &[usize]) -> Vec<(TypeId, f64)> {
    let mut scores: HashMap<_, _> = hits
      .iter()
      .enumerate()
      .map(|(r, &id)| (TypeId(id), 1.5 / (1.0 + 0.18 * r as f64)))
      .collect();
    for (field, d) in direct {
      let score = scores.entry(self.owners[field]).or_default();
      *score = score.max(d / 2.0);
    }
    for (&id, parent) in &self.parents {
      let score = scores.entry(id).or_default();
      *score = (*score + 1.7 * q.relevance(&parent.tokens)) * parent.factor;
    }
    scores.retain(|_, s| *s > 0.0);
    // Snapshot sources: a propagated score cannot start another hop, even in cycles.
    let sources = ranked(scores.clone());
    for (source, score) in sources.into_iter().take(BUDGET) {
      let parent = &self.parents[&source];
      for field in &parent.members {
        let Output::Composite(id) = field.output else { continue };
        let Output::Composite(target) = self.connections.get(&id).copied().unwrap_or(field.output) else {
          continue;
        };
        if target == source {
          continue;
        }
        let m = q.relevance(&field.tokens);
        if parent.root && m == 0.0 && !direct.contains_key(&field.id) {
          continue;
        }
        let incoming = (0.45 * score).min(1.8) * (0.45 + 0.55 * m) * self.parents[&target].factor;
        let current = scores.entry(target).or_default();
        *current = current.max(incoming);
      }
    }
    ranked(scores)
  }

  fn rank_fields(&self, q: &Question, mut direct: HashMap<FieldId, f64>, parents: &[(TypeId, f64)]) -> Vec<usize> {
    for (position, (id, score)) in parents.iter().take(BUDGET).enumerate() {
      let parent = &self.parents[id];
      let wide = (0.25 * (parent.members.len() as f64 / 50.0).max(1.0).log2()).min(1.0);
      let boost = 2.6 / (1.0 + 0.18 * position as f64) + 0.35 * score.min(4.0) - wide;
      for field in &parent.members {
        let m = q.relevance(&field.tokens);
        if parent.root && m == 0.0 && !direct.contains_key(&field.id) {
          continue;
        }
        let leaf = match field.output {
          Output::Leaf { prior } => 0.75 + prior,
          _ => 0.0,
        };
        *direct.entry(field.id).or_default() += boost + 1.75 * m + leaf;
      }
    }
    ranked(direct).into_iter().map(|(id, _)| id.0).collect()
  }
}

fn ranked<K: Ord>(scores: HashMap<K, f64>) -> Vec<(K, f64)> {
  let mut pairs: Vec<_> = scores.into_iter().collect();
  pairs.sort_unstable_by(|(a, x), (b, y)| y.total_cmp(x).then_with(|| a.cmp(b)));
  pairs
}
