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

use super::{Parents, SearchIndex, SearchRequest, split_identifiers};
use crate::codemode::registrar::{
  MAX_SEARCH_LIMIT,
  functions::get_fields::{VIEWER_FIELDS, connection, fields, is_label, refers_to_viewer},
};
use apollo_compiler::ast::OperationType;
use apollo_compiler::collections::{HashMap, HashSet, IndexSet};
use apollo_compiler::schema::ExtendedType;
use tantivy::tokenizer::TextAnalyzer;

#[cfg(test)]
mod tests;

// Keep the retrieval horizon independent of the requested prefix.
const BUDGET: usize = 50;
// A slice may cover many types, while a ranked lookup returns at most MAX_SEARCH_LIMIT individual hits.
const SLICE_HITS: usize = 256;
const _: () = assert!(BUDGET >= MAX_SEARCH_LIMIT);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
  Fields,
  Objects,
  Interfaces,
  Both,
  Mixed,
}

impl Space {
  fn for_request(request: &SearchRequest) -> Option<Self> {
    if request.owner.is_some() {
      return None;
    }
    match request.kinds.as_slice() {
      [] if request.query.contains(char::is_whitespace) => Some(Self::Mixed),
      ["field"] if request.query.contains(char::is_whitespace) => Some(Self::Fields),
      ["object"] => Some(Self::Objects),
      ["interface"] => Some(Self::Interfaces),
      ["object", "interface"] | ["interface", "object"] => Some(Self::Both),
      _ => None,
    }
  }

  fn types(self) -> &'static [&'static str] {
    match self {
      Self::Fields | Self::Both | Self::Mixed => &["object", "interface"],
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
  // A user-defined field may return an introspection type omitted from the index.
  Unindexed,
  Leaf { prior: f64 },
  Composite(TypeId),
  Union(TypeId),
}

struct Member {
  id: FieldId,
  tokens: Vec<String>,
  output: Output,
  label: bool,
  deprecated: bool,
}

struct Parent {
  incoming: usize,
  tokens: Vec<String>,
  members: Vec<Member>,
  root: bool,
  factor: f64,
}

pub(super) struct Graph {
  parents: HashMap<TypeId, Parent>,
  owners: HashMap<FieldId, (TypeId, usize)>,
  connections: HashMap<TypeId, Output>,
  unions: HashMap<TypeId, Vec<TypeId>>,
}

pub(super) fn tokens(analyzer: &mut TextAnalyzer, text: &str) -> Vec<String> {
  let mut words = Vec::new();
  analyzer
    .token_stream(&split_identifiers(text))
    .process(&mut |token| words.push(token.text.clone()));
  words
}

fn initialism(s: &str) -> bool {
  (2..=4).contains(&s.len())
    && !s.eq_ignore_ascii_case("id")
    && s.bytes().all(|b| b.is_ascii_alphabetic())
    && (s.bytes().all(|c| c.is_ascii_uppercase()) || !s.to_ascii_lowercase().contains(['a', 'e', 'i', 'o', 'u', 'y']))
}

fn initials_match(words: &[String], hint: &str) -> bool {
  words.len() == hint.len() && words.iter().zip(hint.chars()).all(|(word, c)| word.starts_with(c))
}

#[derive(Default)]
struct Description {
  terms: f64,
  rarity: f64,
}

#[derive(Default)]
struct Question {
  words: Vec<String>,
  terms: HashSet<String>,
}

impl Question {
  fn new(analyzer: &mut TextAnalyzer, text: &str) -> Option<Self> {
    let words = tokens(analyzer, text);
    let mut terms: HashSet<_> = words.iter().cloned().collect();
    for word in text.split(|c: char| !c.is_ascii_alphabetic() && c != '-') {
      if word.contains('-') && word.len() > 2 {
        terms.extend(tokens(analyzer, &word.replace('-', "")));
      }
    }
    for stop in tokens(analyzer, super::super::STOP) {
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
  /// Recognize compound identifiers and enum values without changing exact search results.
  fn expand_question(
    &self,
    q: &mut Question,
    graph: &Graph,
    analyzer: &mut TextAnalyzer,
    text: &str,
  ) -> tantivy::Result<()> {
    let mut related = HashSet::default();
    for id in self.lexical(text, &["enum_value"], None, BUDGET)? {
      let Some((owner, value)) = self.candidates[id].coordinate.split_once('.') else {
        continue;
      };
      let words = tokens(analyzer, value);
      // An equally named object is a stronger signal than a value in a large enum.
      if words.len() >= 2
        && q.words.windows(words.len()).any(|w| w == words)
        && !graph.parents.values().any(|p| p.tokens == words)
      {
        related.extend(tokens(analyzer, owner));
      }
    }
    for pair in q.words.windows(2) {
      if pair.iter().all(|w| q.terms.contains(w)) {
        related.insert(pair.concat());
      }
    }
    // Expand short forms of compound type names, keeping field-only abbreviations out.
    let initials: HashSet<_> = text
      .split(|c: char| !c.is_ascii_alphabetic())
      .map(|s| s.strip_suffix('s').unwrap_or(s))
      .filter(|s| initialism(s))
      .map(str::to_ascii_lowercase)
      .collect();
    if !initials.is_empty() {
      for parent in graph.parents.values().filter(|p| (2..=4).contains(&p.tokens.len())) {
        let short: String = parent.tokens.iter().filter_map(|w| w.chars().next()).collect();
        if initials.contains(&short) {
          related.extend(parent.tokens.iter().cloned());
        }
      }
    }
    q.terms.extend(related);
    Ok(())
  }

  /// Interpret a terse request as an owner and a field. A slice already includes siblings,
  /// so only strong matches should change the path it shows first.
  fn rank_pair(
    &self,
    graph: &Graph,
    (a, b): (&str, &str),
    reachable: Option<&Parents<'_>>,
    direct: &mut HashMap<FieldId, f64>,
    scores: &mut HashMap<TypeId, f64>,
  ) -> tantivy::Result<()> {
    let mut analyzer = self.searcher.index().tokenizer_for_field(self.context)?;
    let owner = tokens(&mut analyzer, a);
    let field = tokens(&mut analyzer, b);
    if owner.is_empty() || field.is_empty() {
      return Ok(());
    }
    let aliases: HashSet<_> = super::alternatives(b)
      .flat_map(|alt| tokens(&mut analyzer, alt))
      .collect();
    let names: HashSet<_> = super::alternatives(a)
      .flat_map(|alt| tokens(&mut analyzer, alt))
      .collect();
    let acronym = initialism(a);
    let mut matches = HashMap::default();
    for (&id, p) in &graph.parents {
      if reachable.is_some_and(|r| !r.contains_key(self.candidates[id.0].coordinate.as_str())) {
        continue;
      }
      let weight = if p.tokens == owner {
        4.0
      } else if owner.len() == 1 && acronym && initials_match(&p.tokens, &owner[0]) {
        3.0
      } else if owner.len() == 1 && owner[0].len() >= 3 && p.tokens.len() == 1 && p.tokens[0].starts_with(&owner[0]) {
        2.0
      } else if p.tokens.len() == 1 && names.contains(&p.tokens[0]) {
        2.5
      } else if reachable.is_none() && p.tokens.ends_with(&owner) {
        1.0
      } else {
        continue;
      };
      matches.insert(id, weight);
    }
    let mut topics: HashSet<_> = owner.iter().chain(&names).collect();
    if matches.values().all(|&weight| weight < 2.0) {
      for (i, id) in self.lexical(a, Space::Fields.types(), None, 4)?.into_iter().enumerate() {
        if graph.parents.contains_key(&TypeId(id))
          && reachable.is_none_or(|r| r.contains_key(self.candidates[id].coordinate.as_str()))
        {
          matches.entry(TypeId(id)).or_insert(2.5 / (1.0 + 0.5 * i as f64));
          topics.extend(&graph.parents[&TypeId(id)].tokens);
        }
      }
    }
    // Intersect stemmed topics and possible field names in the existing index.
    // Check the member itself because its indexed context also includes other names.
    if reachable.is_none() {
      use tantivy::query::{BooleanQuery, Query};
      let any = |terms: Vec<&String>| {
        Box::new(BooleanQuery::union(
          terms
            .into_iter()
            .map(|w| super::literal(self.context, w, 1.0))
            .collect(),
        )) as Box<dyn Query>
      };
      let terms = vec![
        super::literal(self.kind, "field", 1.0),
        any(topics.iter().copied().collect()),
        any(field.iter().chain(&aliases).collect()),
      ];
      for id in self.top(BooleanQuery::intersection(terms), BUDGET, None)? {
        let k = &graph.member(id).1.tokens;
        if k.iter().any(|w| topics.contains(w))
          && k
            .iter()
            .any(|w| !topics.contains(w) && (aliases.contains(w) || field.contains(w)))
        {
          *direct.entry(FieldId(id)).or_default() += 4.0;
        }
      }
    }
    for (id, weight) in matches {
      let parent = &graph.parents[&id];
      if reachable.is_none() {
        *scores.entry(id).or_default() += weight;
      }
      for member in &parent.members {
        let key = &member.tokens;
        let mut relevance = if key == &field {
          1.0
        } else if key.windows(field.len()).any(|w| w == field) || key.iter().any(|w| aliases.contains(w)) {
          0.8
        } else if field.len() == 1
          && field[0].len() >= 3
          && key
            .iter()
            .any(|w| w.len() >= 3 && (w.starts_with(&field[0]) || field[0].starts_with(w)))
        {
          0.5
        } else {
          0.0
        };
        if reachable.is_none() && key.len() == 1 {
          relevance += 0.25;
        }
        if relevance > 0.0 && (reachable.is_none() || weight >= 2.0 && relevance >= 0.8) {
          *direct.entry(member.id).or_default() += weight * relevance;
          if reachable.is_none() {
            *scores.entry(id).or_default() += 0.35 * relevance;
          }
        }
      }
    }
    Ok(())
  }

  /// Prefer a named owner and field, even across singular and plural spellings.
  fn explicit_field(
    &self,
    graph: &Graph,
    q: &Question,
    (a, b): (&str, &str),
    reachable: Option<&Parents<'_>>,
    hits: &[usize],
    analyzer: &mut TextAnalyzer,
  ) -> Option<usize> {
    let allowed = |owner: &str| reachable.is_none_or(|r| r.contains_key(owner));
    let folded = super::fold(&format!("{a}.{b}"));
    if let Some(id) = hits.iter().copied().find(|&id| {
      let coordinate = &self.candidates[id].coordinate;
      let (owner, _) = coordinate.split_once('.').expect("field coordinate");
      allowed(owner) && (super::fold(coordinate) == folded || tokens(analyzer, coordinate) == q.words)
    }) {
      return Some(id);
    }
    // A common stem can crowd the requested owner out of the lexical window.
    let matching = graph
      .parents
      .iter()
      .filter(|(id, p)| {
        !p.tokens.is_empty() && q.words.starts_with(&p.tokens) && allowed(&self.candidates[id.0].coordinate)
      })
      .flat_map(|(_, p)| {
        p.members
          .iter()
          .filter(|m| !m.tokens.is_empty() && q.words[p.tokens.len()..] == m.tokens)
          .map(|m| m.id.0)
      })
      .min();
    matching.or_else(|| {
      // A joined name like "cat name" should outrank an inferred expansion of "cat".
      let joined = super::fold(&format!("{a}{b}"));
      hits.iter().copied().find(|&id| {
        self.candidates[id]
          .coordinate
          .split_once('.')
          .is_some_and(|(owner, name)| allowed(owner) && super::fold(name) == joined)
      })
    })
  }

  /// Use the number of incoming links to resolve common field names on different records.
  pub(super) fn word_fields(&self, request: &SearchRequest, ids: Vec<usize>) -> tantivy::Result<Vec<usize>> {
    if ids.len() < 2 {
      return Ok(ids);
    }
    let word = request.query.as_str();
    let mut analyzer = self.searcher.index().tokenizer_for_field(self.context)?;
    let graph = self.graph.get_or_init(|| Graph::build(self, &mut analyzer));
    let query = self.schema.root_operation(OperationType::Query).map(|t| t.as_str());
    let parts = |id: usize| self.candidates[id].coordinate.split_once('.').expect("field");
    let mut ranked = IndexSet::default();
    let first = ids[0];
    // Keep an entry point first, then resolve tied literal names by owner reuse.
    let mut literal: Vec<_> = ids
      .iter()
      .copied()
      .filter(|&id| parts(id).1 == word && !graph.member(id).1.deprecated)
      .collect();
    if literal.is_empty() || parts(first).1 != word || graph.member(first).0.root {
      ranked.insert(first);
    }
    literal.sort_by_key(|&id| std::cmp::Reverse(graph.member(id).0.incoming));
    ranked.extend(literal.into_iter().take(2));
    // Preserve early compound matches and entry points, including abbreviations.
    let mut scores = Vec::with_capacity(ids.len());
    for (i, id) in ids.into_iter().enumerate() {
      let (ty, key) = parts(id);
      let root = query == Some(ty);
      let (owner, member) = graph.member(id);
      if i < 5
        && key != word
        && !member.deprecated
        && (root
          || super::fold(key) == word
          || split_identifiers(key)
            .split_ascii_whitespace()
            .any(|w| w.eq_ignore_ascii_case(word)))
      {
        ranked.insert(id);
      }
      let links = if root { 10.0 } else { 1.0 + owner.incoming as f64 };
      let label = member.label && matches!(member.output, Output::Leaf { .. });
      let weight = links * if label { 10.0 } else { 1.0 };
      let rank = (i + 1) as f64 * if member.deprecated { 4.0 } else { 1.0 };
      scores.push((id, weight / rank));
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.extend(scores.into_iter().map(|(id, _)| id));
    if word.len() < 3 {
      return Ok(ranked.into_iter().collect());
    }
    // Keep the leading matches ahead of related fields on the same records.
    let mut combined = IndexSet::default();
    combined.extend(ranked.iter().copied().take(5));
    let mut nearby = self
      .in_space(request, None, Space::Fields)?
      .unwrap_or_default()
      .into_iter();
    for id in ranked {
      combined.insert(id);
      combined.extend(nearby.next());
    }
    combined.extend(nearby);
    Ok(combined.into_iter().take(MAX_SEARCH_LIMIT).collect())
  }

  pub(super) fn discover(
    &self,
    request: &SearchRequest,
    reachable: Option<&Parents<'_>>,
  ) -> tantivy::Result<Option<Vec<usize>>> {
    let space = match Space::for_request(request) {
      Some(space) => space,
      // A single type name, acronym or enum literal can identify a path without naming a field.
      None
        if reachable.is_some()
          && (request.query.starts_with(char::is_uppercase) || request.query.eq_ignore_ascii_case("whoami"))
          && !request.query.contains('.') =>
      {
        Space::Fields
      }
      None => return Ok(None),
    };
    self.in_space(request, reachable, space)
  }
  pub(super) fn related_fields(&self, request: &SearchRequest, owners: &Parents<'_>) -> tantivy::Result<Vec<usize>> {
    Ok(self.in_space(request, Some(owners), Space::Fields)?.unwrap_or_default())
  }

  fn in_space(
    &self,
    request: &SearchRequest,
    reachable: Option<&Parents<'_>>,
    space: Space,
  ) -> tantivy::Result<Option<Vec<usize>>> {
    let mut lexical = Vec::new();
    if space == Space::Mixed {
      lexical = self.lexical(&request.query, &[], None, MAX_SEARCH_LIMIT)?;
      if let Some(ids) = self.spaced_name(request, &lexical)? {
        return Ok(Some(ids));
      }
    }
    let mut analyzer = self.searcher.index().tokenizer_for_field(self.context)?;
    let hint = space != Space::Fields && !request.query.contains(char::is_whitespace);
    if hint && !request.query.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
      return Ok(None);
    }
    let mut q = match Question::new(&mut analyzer, &request.query) {
      Some(q) => q,
      // A collapsed field name can be longer than a token in the text index.
      None if hint => Question::default(),
      None => return Ok(None),
    };
    let type_hits = self.lexical(&request.query, space.types(), None, BUDGET)?;
    if hint
      && type_hits
        .first()
        .is_some_and(|&id| super::fold(&self.candidates[id].coordinate) == super::fold(&request.query))
    {
      return Ok(Some(type_hits.into_iter().take(request.limit).collect()));
    }
    let mut field_hits = self.lexical(&request.query, &["field"], None, BUDGET)?;
    // Other roots can help identify related types. Backfill any reachable hits they crowded out.
    if let Some(owners) = reachable
      && field_hits.len() == BUDGET
      && field_hits.iter().any(|&id| {
        self.candidates[id]
          .coordinate
          .split_once('.')
          .is_some_and(|(owner, _)| !owners.contains_key(owner))
      })
    {
      for id in self.reachable_fields(&request.query, owners, BUDGET)? {
        if !field_hits.contains(&id) {
          field_hits.push(id);
        }
      }
    }
    let pair = super::word_pair(&request.query);
    // Both words might be abbreviations, so neither appears in the lexical index.
    let abbreviated = matches!(space, Space::Fields | Space::Mixed)
      && pair.is_some_and(|(a, b)| {
        initialism(a) || super::alternatives(a).next().is_some() || super::alternatives(b).next().is_some()
      });
    let acronym = hint && initialism(&request.query);
    if reachable.is_none() && field_hits.is_empty() && type_hits.is_empty() && !abbreviated && !acronym {
      return Ok(None);
    }
    let graph = self.graph.get_or_init(|| Graph::build(self, &mut analyzer));
    if reachable.is_some() {
      self.expand_question(&mut q, graph, &mut analyzer, &request.query)?;
    }
    let mut direct: HashMap<_, _> = field_hits
      .iter()
      .enumerate()
      .map(|(rank, &id)| (FieldId(id), 1.7 / (1.0 + 0.12 * rank as f64)))
      .collect();
    let (mut types, links) = graph.type_scores(&q, &direct, &type_hits, space);
    let mut descriptions = if reachable.is_none() && (space != Space::Fields || pair.is_none()) {
      self.description_hits(&q)?
    } else {
      HashMap::default()
    };
    let mut records = Vec::new();
    if space != Space::Fields {
      // Links boost returned records, but must not boost all their fields a second time.
      let base = (space == Space::Mixed).then(|| types.clone());
      for (id, strength) in links {
        *types.entry(id).or_default() += 2.0 * strength;
      }
      records = graph.rank_types(self, request, &q, &direct, &descriptions, types);
      let Some(base) = base else { return Ok(Some(records)) };
      types = base;
    }
    let explicit = if let Some(words) = pair {
      self.rank_pair(graph, words, reachable, &mut direct, &mut types)?;
      self.explicit_field(graph, &q, words, reachable, &field_hits, &mut analyzer)
    } else {
      None
    };
    // For ambiguous phrases, prefer reusable records to one-off helper types.
    if reachable.is_none() && pair.is_none() {
      for (id, score) in &mut types {
        let incoming = graph.parents[id].incoming as f64;
        *score *= 1.0 + incoming.ln_1p().min(5.0) / 4.0;
      }
    }
    let parents = ranked(types, BUDGET);
    if let Some(reachable) = reachable {
      let mut ids = graph.slice(self, &q, &direct, &parents, reachable);
      let mut preferred = explicit;
      if preferred.is_none()
        && q.words.len() <= 8
        && let Some(id) = self.described_path(&q, reachable, &mut analyzer)?
      {
        preferred = ids
          .iter()
          .take(BUDGET)
          .copied()
          .find(|&i| q.words == tokens(&mut analyzer, &self.candidates[i].coordinate))
          .or(Some(id));
      }
      if let Some(id) = preferred {
        ids.retain(|&i| i != id);
        ids.insert(0, id);
        ids.truncate(SLICE_HITS);
      }
      // An uppercase keyword can match only another root. Retry inside the requested root.
      if ids.is_empty() && !field_hits.is_empty() && request.query.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Ok(None);
      }
      return Ok(Some(ids));
    }
    if pair.is_some() {
      descriptions.clear();
    }
    let ranked = graph.rank_fields(&q, direct, &parents, &descriptions);
    // Protect strong lexical hits from being crowded out by a high-ranked parent.
    let mut ids = IndexSet::default();
    if pair.is_none() {
      let name: String = super::letters(&request.query).collect();
      // A command can have the same name as a field on its payload.
      let hits = ranked.iter().chain(&field_hits).copied();
      if let Some(id) = hits
        .clone()
        .find(|&id| graph.member(id).0.root && self.spells(id, &name))
      {
        ids.insert(id);
      } else if !ranked.first().is_some_and(|&id| self.spells(id, &name)) {
        if let Some(id) = hits.clone().find(|&id| self.spells(id, &name)) {
          ids.insert(id);
        } else if (3..=8).contains(&q.words.len())
          && let Some(path) = graph.named_path(&q.words, hits)
        {
          ids.extend(path);
        }
      }
    }
    ids.extend(explicit);
    let protected = 8 - ids.len();
    ids.extend(ranked.iter().take(protected).copied());
    ids.extend(field_hits.into_iter().take(2));
    ids.extend(ranked.into_iter().skip(protected));
    if let Some(words) = pair {
      self.pair_fields(graph, &q, words, &mut ids)?;
    }
    if (2..=8).contains(&q.words.len()) {
      self.owner_clues(graph, &q, &parents, &mut ids)?;
    }
    let fields = ids.into_iter().take(request.limit).collect();
    Ok(Some(if space == Space::Mixed {
      self.interleave(request, fields, records, lexical)
    } else {
      fields
    }))
  }

  /// A type name can precede or follow a field name or a short clue from its description.
  fn owner_clues(
    &self,
    graph: &Graph,
    q: &Question,
    parents: &[(TypeId, f64)],
    ids: &mut IndexSet<usize>,
  ) -> tantivy::Result<()> {
    let Some(&first) = ids.first() else { return Ok(()) };
    let rest = |p: &Parent| {
      let name = p.tokens.as_slice();
      q.words
        .strip_prefix(name)
        .or_else(|| q.words.strip_suffix(name))
        .filter(|other| !name.is_empty() && !other.is_empty())
    };
    let (parent, leader) = graph.member(first);
    if q.words == leader.tokens || rest(parent) == Some(leader.tokens.as_slice()) {
      return Ok(());
    }

    let mut named = Vec::new();
    let mut described = Vec::new();
    let mut preserve = q.words.len() == 2 && leader.tokens.iter().any(|w| q.terms.contains(w));
    for (id, _) in parents {
      let p = &graph.parents[id];
      let Some(words) = rest(p) else { continue };
      // Two-word names already have a dedicated ranking for owner and field pairs.
      if q.words.len() > 2 {
        named.extend(
          p.members
            .iter()
            .filter(|m| !m.deprecated && m.tokens == words)
            .map(|m| m.id.0),
        );
      }
      if !named.is_empty() || words.len() > 2 || !words.iter().all(|w| q.terms.contains(w)) {
        continue;
      }
      let mut terms = vec![super::literal(self.owner, &self.candidates[id.0].coordinate, 1.0)];
      terms.extend(words.iter().map(|w| super::literal(self.description, w, 1.0)));
      let hits = self.top(tantivy::query::BooleanQuery::intersection(terms), 6, None)?;
      // Common boilerplate should not displace a name match.
      if (1..=5).contains(&hits.len()) {
        preserve |= leader.tokens.windows(words.len()).any(|w| w == words);
        described.extend(hits.into_iter().filter(|&id| !graph.member(id).1.deprecated));
      }
    }
    preserve &= named.is_empty();
    let mut matches = if named.is_empty() { described } else { named };
    if !matches.is_empty() {
      matches.sort_by_key(|id| ids.get_index_of(id).unwrap_or(usize::MAX));
      let clues = matches.into_iter().take(if preserve { 2 } else { 4 });
      *ids = ids
        .iter()
        .take(usize::from(preserve))
        .copied()
        .chain(clues)
        .chain(ids.iter().copied())
        .collect();
    }
    Ok(())
  }

  /// A rare word in a field description can identify both the field and the record that owns it.
  fn description_hits(&self, q: &Question) -> tantivy::Result<HashMap<FieldId, Description>> {
    let mut descriptions = HashMap::<FieldId, Description>::default();
    if q.terms.len() <= BUDGET {
      for term in &q.terms {
        let hits = self.field_matches(self.description, &[term], SLICE_HITS)?;
        if (1..SLICE_HITS).contains(&hits.len()) {
          let weight = 1.0 + f64::from((SLICE_HITS / hits.len()).ilog2());
          for id in hits {
            let hit = descriptions.entry(FieldId(id)).or_default();
            hit.terms += 1.0;
            hit.rarity += weight;
          }
        }
      }
    }
    Ok(descriptions)
  }

  /// Intersect postings for output fields only. A capped list cannot establish a rare match.
  fn field_matches(&self, field: tantivy::schema::Field, words: &[&str], limit: usize) -> tantivy::Result<Vec<usize>> {
    let mut terms = vec![super::literal(self.kind, "field", 1.0)];
    terms.extend(words.iter().map(|w| super::literal(field, w, 1.0)));
    self.top(tantivy::query::BooleanQuery::intersection(terms), limit, None)
  }

  /// Promote a few two-word matches from the search index, independent of the requested limit.
  fn pair_fields(
    &self,
    graph: &Graph,
    q: &Question,
    (left, right): (&str, &str),
    hits: &mut IndexSet<usize>,
  ) -> tantivy::Result<()> {
    let (Some(&first), [a, b]) = (hits.first(), q.words.as_slice()) else {
      return Ok(());
    };
    if q.terms.len() != 2 {
      return Ok(());
    }
    let docs = self.field_matches(self.description, &[a, b], BUDGET)?;
    let mut candidates = hits.clone();
    candidates.extend(self.field_matches(self.context, &[a, b], BUDGET)?);
    candidates.extend(docs.iter().copied());

    // When a single matching owner describes the term, try similarly named fields on its items.
    let support = self.field_matches(self.description, &[b], BUDGET)?;
    let mut hints = support
      .iter()
      .map(|&id| graph.member(id))
      .filter(|(p, m)| m.tokens.len() > 1 && p.tokens.iter().any(|t| t == a || a.len() >= 3 && t.starts_with(a)));
    let prior = |id| hits.get_index_of(&id).map_or(0.0, |i| 2.0 / (1.0 + 0.15 * i as f64));
    let mut scores = HashMap::default();
    if let Some((p, m)) = hints.next()
      && support.len() < BUDGET
      && hints.next().is_none()
    {
      let family = match graph.connections.get(&graph.owners[&m.id].0) {
        Some(Output::Composite(t)) => &graph.parents[t],
        _ => p,
      };
      for f in &family.members {
        if !f.deprecated && f.tokens.len() > 1 && f.tokens.iter().any(|w| w.len() >= 4 && m.tokens.contains(w)) {
          scores.insert(f.id.0, 1.0 + prior(f.id.0));
        }
      }
    }
    let joined = super::fold(&format!("{left}{right}"));
    let plural = |s: &str| s.ends_with('s') && !["ss", "us", "is"].iter().any(|end| s.ends_with(end));
    let head = &graph.member(first).1.tokens;
    for id in candidates {
      let (owner, name) = self.candidates[id].coordinate.split_once('.').expect("field");
      let (parent, m) = graph.member(id);
      let k = &m.tokens;
      let pos = hits.get_index_of(&id);
      let role = parent.tokens.last() == Some(a);
      let many = plural(right)
        && (plural(name) || matches!(m.output, Output::Composite(t) if graph.connections.contains_key(&t)));
      let named = name.eq_ignore_ascii_case(right)
        && (owner.eq_ignore_ascii_case(left)
          || initialism(left)
          || owner.to_ascii_lowercase().starts_with(a)
          || super::alternatives(left).any(|w| owner.eq_ignore_ascii_case(w)));
      let weight = match (k.contains(a), k.contains(b)) {
        _ if id == first && (named || role && k.first() == Some(b) && (!plural(right) || k.len() > 1)) => 20.0,
        _ if m.deprecated => continue,
        _ if super::fold(name) == joined => 12.0,
        (true, true) if k.windows(2).any(|w| w == q.words) => 6.0 + 4usize.saturating_sub(k.len()) as f64,
        (_, true) if role => 5.0 + f64::from(k.len() == 1),
        (true, true) => 3.0 + 4usize.saturating_sub(k.len()) as f64,
        (x, y) if (x || y) && docs.len() < BUDGET && docs.contains(&id) => 3.0 + f64::from(parent.root),
        _ if many && !head.contains(b) && (role || k.first() == Some(a)) && pos.is_some_and(|i| i < 20) => 0.5,
        _ => continue,
      };
      scores.insert(id, weight + 3.0 * f64::from(many) + prior(id));
    }
    let prefix = ranked(scores, 4).into_iter().map(|(id, _)| id);
    *hits = prefix.chain(hits.iter().copied()).collect();
    Ok(())
  }

  /// A field with a generic name may be described precisely. Promote it only
  /// when it completes a unique path supported by rare descriptions.
  fn described_path(
    &self,
    q: &Question,
    parents: &Parents<'_>,
    analyzer: &mut TextAnalyzer,
  ) -> tantivy::Result<Option<usize>> {
    use tantivy::{Term, query::BooleanQuery};
    let words: IndexSet<_> = q
      .words
      .iter()
      .filter(|w| q.terms.contains(*w))
      .map(String::as_str)
      .collect();
    if !(2..=6).contains(&words.len()) {
      return Ok(None);
    }
    let mut hits = HashMap::<&str, (usize, u8)>::default();
    for (i, &term) in words.iter().enumerate() {
      let term = Term::from_field_text(self.description, term);
      if self.searcher.doc_freq(&term)? > BUDGET as u64 {
        return Ok(None);
      }
      for id in self.top(BooleanQuery::new_multiterms_query(vec![term]), BUDGET, None)? {
        hits.entry(&self.candidates[id].coordinate).or_insert((id, 0)).1 |= 1 << i;
      }
    }
    let all = (1u8 << words.len()) - 1;
    let mut winner = None;
    let deprecated = |owner: &str, field: &str| {
      fields(&self.schema.types[owner]).is_some_and(|fields| fields[field].directives.has("deprecated"))
    };
    'candidates: for (&key, &(id, own)) in &hits {
      if self.candidates[id].kind != "field" {
        continue;
      }
      let (mut owner, field) = key.split_once('.').expect("field coordinate");
      if !parents.contains_key(owner) || deprecated(owner, field) {
        continue;
      }
      let mut seen = 0;
      let mut collect = |coord: &str| {
        if let Some((_, terms)) = hits.get(coord) {
          seen |= *terms;
        }
        for word in tokens(analyzer, coord) {
          if let Some(i) = words.get_index_of(word.as_str()) {
            seen |= 1 << i;
          }
        }
      };
      for _ in 0..8 {
        let Some(&(from, via)) = parents.get(owner) else { break };
        if from == owner {
          break;
        }
        collect(owner);
        if let Some(via) = via {
          if deprecated(from, via) {
            continue 'candidates;
          }
          collect(&format!("{from}.{via}"));
        }
        owner = from;
      }
      if seen == 0 || seen == all || seen | own != all {
        continue;
      }
      if tokens(analyzer, field)
        .iter()
        .any(|t| words.get_index_of(t.as_str()).is_some_and(|i| seen & (1 << i) == 0))
      {
        continue;
      }
      if winner.replace(id).is_some() {
        return Ok(None);
      }
    }
    Ok(winner)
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
    for (name, _) in parents_by_name.clone() {
      if let Some(page) = connection(schema, name) {
        let id = TypeId(ids[name]);
        wrappers.insert(id);
        if let Some(&edge) = page.edge.and_then(|edge| ids.get(edge)) {
          wrappers.insert(TypeId(edge));
        }
        connections.insert(id, page.item);
      }
    }
    let roots = [
      OperationType::Query,
      OperationType::Mutation,
      OperationType::Subscription,
    ]
    .map(|op| schema.root_operation(op).map(|n| n.as_str()));
    // Count a connection once at its item type. Exclude the wrapping nodes and self-references.
    let mut incoming = HashMap::<&str, usize>::default();
    let mut counts = HashMap::<&str, usize>::default();
    for (name, members) in parents_by_name.clone() {
      if !wrappers.contains(&TypeId(ids[name])) {
        for (key, field) in members {
          if matches!(
            schema.types[field.ty.inner_named_type()],
            ExtendedType::Scalar(_) | ExtendedType::Enum(_)
          ) {
            *counts.entry(key.as_str()).or_default() += 1;
          } else if !field.directives.has("deprecated") {
            let ty = field.ty.inner_named_type().as_str();
            let target = ids
              .get(ty)
              .and_then(|id| connections.get(&TypeId(*id)))
              .copied()
              .unwrap_or(ty);
            if target != name {
              *incoming.entry(target).or_default() += 1;
            }
          }
        }
      }
    }
    let unions = schema
      .types
      .iter()
      .filter_map(|(name, ty)| {
        let ExtendedType::Union(union) = ty else {
          return None;
        };
        let members = union
          .members
          .iter()
          .filter_map(|member| ids.get(member.as_str()).copied().map(TypeId))
          .collect();
        Some((TypeId(ids[name.as_str()]), members))
      })
      .collect();
    let output = |name: &str, key: &str| match &schema.types[name] {
      ExtendedType::Object(_) | ExtendedType::Interface(_) => ids
        .get(name)
        .map_or(Output::Unindexed, |&id| Output::Composite(TypeId(id))),
      ExtendedType::Union(_) => Output::Union(TypeId(ids[name])),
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
        owners.insert(id, (parent, members.len()));
        members.push(Member {
          id,
          tokens: tokens(analyzer, key),
          output: output(field.ty.inner_named_type(), key),
          label: is_label(key.as_str()),
          deprecated: field.directives.has("deprecated"),
        });
      }
      parents.insert(
        parent,
        Parent {
          incoming: incoming.get(name).copied().unwrap_or_default(),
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
      unions,
    }
  }

  fn member(&self, id: usize) -> (&Parent, &Member) {
    let (owner, offset) = self.owners[&FieldId(id)];
    let parent = &self.parents[&owner];
    (parent, &parent.members[offset])
  }

  fn target(&self, field: &Member) -> Output {
    match field.output {
      Output::Composite(t) => self.connections.get(&t).copied().unwrap_or(field.output),
      output => output,
    }
  }

  // Match a relationship and a value such as “open orders total count”.
  fn named_path(&self, words: &[String], hits: impl Iterator<Item = usize>) -> Option<[usize; 2]> {
    let mut seen = HashSet::default();
    for id in hits {
      let (_, edge) = self.member(id);
      if edge.deprecated || edge.tokens.is_empty() {
        continue;
      }
      let Some(rest) = words.strip_prefix(&edge.tokens[..]).filter(|r| !r.is_empty()) else {
        continue;
      };
      for target in [edge.output, self.target(edge)] {
        let Output::Composite(to) = target else {
          continue;
        };
        if !seen.insert((to, rest.len())) {
          continue;
        }
        if let Some(f) = self.parents[&to]
          .members
          .iter()
          .find(|f| f.tokens == rest && !f.deprecated && matches!(f.output, Output::Leaf { .. }))
        {
          return Some([f.id.0, id]);
        }
      }
    }
    None
  }

  fn type_scores(
    &self,
    q: &Question,
    direct: &HashMap<FieldId, f64>,
    hits: &[usize],
    space: Space,
  ) -> (HashMap<TypeId, f64>, HashMap<TypeId, f64>) {
    let mut scores: HashMap<_, _> = hits
      .iter()
      .enumerate()
      .map(|(r, &id)| (TypeId(id), 1.5 / (1.0 + 0.18 * r as f64)))
      .collect();
    for (field, d) in direct {
      let score = scores.entry(self.owners[field].0).or_default();
      *score = score.max(d / 2.0);
    }
    for (&id, parent) in &self.parents {
      let score = scores.get(&id).copied().unwrap_or_default() + 1.7 * q.relevance(&parent.tokens);
      if score > 0.0 {
        scores.insert(id, score * parent.factor);
      }
    }
    // Snapshot sources: a propagated score cannot start another hop, even in cycles.
    let sources = ranked(scores.clone(), BUDGET);
    let mut links = HashMap::<TypeId, f64>::default();
    for (source, score) in sources {
      let parent = &self.parents[&source];
      for field in &parent.members {
        let Output::Composite(target) = self.target(field) else {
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
        if space != Space::Fields && !field.deprecated {
          let best = links.entry(target).or_default();
          *best = best.max(incoming);
        }
      }
    }
    (scores, links)
  }

  /// A slice needs links into matching types as well as matches on those types.
  fn slice(
    &self,
    index: &SearchIndex,
    q: &Question,
    direct: &HashMap<FieldId, f64>,
    parents: &[(TypeId, f64)],
    reachable: &Parents<'_>,
  ) -> Vec<usize> {
    let Some((&root, _)) = reachable.first() else {
      return Vec::new();
    };
    // A short search can name an entity and a value but omit the relationship between them.
    let mut terms: Vec<_> = q
      .words
      .iter()
      .filter(|w| q.words.len() <= 8 && q.terms.contains(*w))
      .collect();
    terms.sort_unstable();
    terms.dedup();
    let mut aliases = HashMap::<TypeId, Vec<&String>>::default();
    let mut supplies = HashMap::default();
    let mut pairs = HashSet::default();

    // Each matched owner can lift its targets once, even when the schema contains cycles.
    let initial: HashMap<_, _> = parents.iter().copied().collect();
    let mut weights = HashMap::<TypeId, f64>::default();
    let personal = q.words.iter().any(|word| refers_to_viewer(word));
    for (&owner, parent) in &self.parents {
      let name = index.candidates[owner.0].coordinate.as_str();
      if !reachable.contains_key(name) {
        continue;
      }
      let is_root = name == root;
      let mut weight = initial.get(&owner).copied().unwrap_or_default();
      // Match a versioned name such as AddressV2 when the user asks for an address.
      if let Some((suffix, name)) = parent.tokens.split_last()
        && suffix.strip_prefix('v').is_some_and(|n| n.parse::<u32>().is_ok())
      {
        weight = weight.max(2.0 * q.relevance(name));
      }
      if weight == 0.0 && !is_root {
        continue;
      }
      let score = weights.entry(owner).or_default();
      *score = score.max(weight);
      for field in &parent.members {
        let Output::Composite(id) = self.target(field) else {
          continue;
        };
        if is_root && terms.len() >= 2 {
          for word in field.tokens.iter().filter(|w| terms.contains(w)) {
            aliases.entry(id).or_default().push(word);
          }
        }
        let relevance = q.relevance(&field.tokens);
        let strength = if is_root {
          let name = index.candidates[field.id.0].coordinate.rsplit('.').next();
          if personal && name.is_some_and(|n| VIEWER_FIELDS.contains(&n)) {
            3.0
          } else {
            2.0 * relevance
          }
        } else {
          (0.65 * weight * relevance).min(2.0)
        };
        if strength > 0.0 {
          let score = weights.entry(id).or_default();
          *score = score.max(strength);
        }
      }
    }

    // Prefer entry points near the root. Reward a link when both endpoints are relevant.
    let mut scores = HashMap::default();
    let mut union_weights = HashMap::default();
    for (&id, parent) in &self.parents {
      let name = index.candidates[id.0].coordinate.as_str();
      let Some(&(from, _)) = reachable.get(name) else {
        continue;
      };
      // Look for one missing word when the owner or its entry point accounts for the rest.
      let value = if terms.len() > parent.tokens.len() {
        let alias = aliases.get(&id);
        let mut rest = terms
          .iter()
          .copied()
          .filter(|word| !parent.tokens.contains(word) && !alias.is_some_and(|a| a.contains(word)));
        match (rest.next(), rest.next()) {
          (Some(word), None) => Some(word),
          _ => None,
        }
      } else {
        None
      };
      let weight = weights.get(&id).copied().unwrap_or_default();
      let entry = if name == root {
        2.6
      } else if from == root {
        1.2
      } else {
        0.0
      };
      for field in &parent.members {
        let lexical = direct.get(&field.id).copied().unwrap_or_default();
        let target = self.target(field);
        let m = q.relevance(&field.tokens);
        let linked = match target {
          // Repeating the owner's name in a compound field is weak evidence for a self-link.
          Output::Composite(t) if t != id || field.tokens.len() == 1 || m >= 0.5 => {
            weights.get(&t).copied().unwrap_or_default()
          }
          // Many matching fields may share one wide union. Score its members once per question.
          Output::Union(t) if m > 0.0 || lexical > 0.0 => *union_weights.entry(t).or_insert_with(|| {
            self.unions[&t]
              .iter()
              .filter_map(|t| weights.get(t).copied())
              .fold(0.0, f64::max)
          }),
          _ => 0.0,
        };
        // Credit both the relationship and the matching value, even if the value takes arguments.
        // Inspect each target once per missing term, including when many links return the same type.
        if let Some(word) = value
          && let Output::Composite(t) = target
          && id != t
          && !field.tokens.contains(word)
          && *supplies.entry((t, word)).or_insert_with(|| {
            if !reachable.contains_key(index.candidates[t.0].coordinate.as_str()) {
              return false;
            }
            let mut found = false;
            for child in &self.parents[&t].members {
              if matches!(child.output, Output::Leaf { .. }) && child.tokens.contains(word) {
                pairs.insert(child.id);
                found = true;
              }
            }
            found
          })
        {
          pairs.insert(field.id);
        }
        // A matching scalar on a weakly related owner has less support than a matching link.
        let lexical_weight = if !terms.is_empty() && weight < 0.5 && matches!(target, Output::Leaf { .. }) {
          0.8
        } else {
          1.6
        };
        let score = match target {
          Output::Leaf { prior } => weight * (0.8 + prior + 1.6 * m),
          _ if linked + lexical + m > 0.0 => (weight + entry) * (0.30 + 0.34 * linked + 0.7 * m),
          _ if !parent.root => weight * 0.8,
          _ => 0.0,
        } + lexical_weight * lexical;
        if score > 0.0 {
          scores.insert(field.id, score);
        }
      }
    }
    for field in pairs {
      *scores.entry(field).or_default() += 1.0;
    }
    ranked(scores, SLICE_HITS).into_iter().map(|(id, _)| id.0).collect()
  }

  fn rank_types(
    &self,
    index: &SearchIndex,
    request: &SearchRequest,
    q: &Question,
    direct: &HashMap<FieldId, f64>,
    descriptions: &HashMap<FieldId, Description>,
    mut types: HashMap<TypeId, f64>,
  ) -> Vec<usize> {
    let hint = !request.query.contains(char::is_whitespace);
    let literal = super::fold(&request.query.replace(char::is_whitespace, ""));
    if hint {
      // A field identifies its owner. At an operation root, prefer the returned record.
      for (&id, &lexical) in direct {
        let (owner, k) = self.owners[&id];
        let parent = &self.parents[&owner];
        let field = &parent.members[k];
        if field.deprecated || parent.factor < 1.0 {
          continue;
        }
        let target = match self.target(field) {
          Output::Composite(t) if parent.root => t,
          _ => owner,
        };
        let (_, name) = index.candidates[id.0].coordinate.split_once('.').expect("field");
        let bonus = if super::fold(name) == literal {
          if parent.root { 8.0 } else { 5.0 }
        } else {
          0.0
        };
        let score = types.entry(target).or_default();
        *score = score.max(lexical + bonus);
      }
    }
    if hint && initialism(&request.query) {
      for (&id, parent) in &self.parents {
        if initials_match(&parent.tokens, &literal) {
          *types.entry(id).or_default() += 5.0 * parent.factor;
        }
      }
    }
    if !request.kinds.is_empty() {
      types.retain(|id, _| request.kinds.contains(&index.candidates[id.0].kind));
    }
    let pair = super::word_pair(&request.query).is_some();
    for (&id, score) in &mut types {
      let parent = &self.parents[&id];
      // A spaced type name is stronger evidence than a field on a similarly named record.
      if parent.tokens == q.words
        && (hint && !q.words.is_empty() || super::fold(&index.candidates[id.0].coordinate) == literal)
      {
        *score += 20.0;
      } else if pair && !parent.tokens.is_empty() && q.words.starts_with(&parent.tokens) {
        *score += 2.0;
      }
      if !parent.root && !descriptions.is_empty() {
        let support: f64 = parent
          .members
          .iter()
          .filter(|f| !f.deprecated)
          .filter_map(|f| descriptions.get(&f.id).map(|hit| hit.rarity))
          .sum();
        *score += parent.factor * (0.25 * support).ln_1p();
      }
    }
    ranked(types, request.limit).into_iter().map(|(id, _)| id.0).collect()
  }

  fn rank_fields(
    &self,
    q: &Question,
    mut direct: HashMap<FieldId, f64>,
    parents: &[(TypeId, f64)],
    descriptions: &HashMap<FieldId, Description>,
  ) -> Vec<usize> {
    let weights: HashMap<_, _> = parents
      .iter()
      .enumerate()
      .map(|(position, &(id, score))| (id, (1.0 / (1.0 + 0.1 * position as f64), score)))
      .collect();
    let mut links = HashMap::default();
    for (id, parent) in &self.parents {
      let (proximity, score) = weights.get(id).copied().unwrap_or_default();
      if proximity == 0.0 && !parent.root {
        continue;
      }
      let wide = (0.25 * (parent.members.len() as f64 / 50.0).max(1.0).log2()).min(1.0);
      let boost = 2.6 * proximity + 0.35 * score.min(4.0) - wide + q.relevance(&parent.tokens);
      for field in &parent.members {
        let simple = f64::from(field.tokens.len() == 1);
        let lexical = direct.get(&field.id).copied().unwrap_or_default();
        // A field returning the requested type can be its only entry point.
        if let Output::Composite(target) = self.target(field)
          && let Some(&(_, linked)) = weights.get(&target)
        {
          let entry = f64::from(parent.root);
          links.insert(field.id, (proximity + entry) * linked + lexical + entry + 1.5 * simple);
        }
        let m = q.relevance(&field.tokens);
        if proximity == 0.0 || parent.root && m == 0.0 && lexical == 0.0 {
          continue;
        }
        let leaf = match field.output {
          Output::Leaf { prior } => {
            0.75
              + prior
              + if field.label && parent.members.len() > 8 {
                1.5
              } else {
                0.0
              }
          }
          _ => 0.0,
        };
        let score = direct.entry(field.id).or_default();
        *score += boost + 1.75 * m + leaf + 0.2 * simple + descriptions.get(&field.id).map_or(0.0, |d| d.terms);
        if field.deprecated {
          *score *= 0.4;
        }
      }
    }
    // Interleave links without letting a large record crowd them out.
    let mut paths = ranked(links, BUDGET).into_iter().map(|(id, _)| id.0);
    let mut hits = IndexSet::default();
    for group in ranked(direct, BUDGET).chunks(3) {
      hits.extend(group.iter().map(|(id, _)| id.0));
      if let Some(link) = paths.find(|id| !hits.contains(id)) {
        hits.insert(link);
      }
    }
    hits.extend(paths);
    hits.into_iter().take(BUDGET).collect()
  }
}

fn ranked<K: Ord>(scores: HashMap<K, f64>, limit: usize) -> Vec<(K, f64)> {
  let mut pairs: Vec<_> = scores.into_iter().collect();
  let order = |(a, x): &(K, f64), (b, y): &(K, f64)| y.total_cmp(x).then_with(|| a.cmp(b));
  if pairs.len() > limit {
    pairs.select_nth_unstable_by(limit, order);
    pairs.truncate(limit);
  }
  pairs.sort_unstable_by(order);
  pairs
}
