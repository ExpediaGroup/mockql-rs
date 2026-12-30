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

//! Render a byte-bounded SDL excerpt from an operation root. The output parses as SDL
//! but is not a replacement server schema: kept types may be bare stubs.

use super::super::search_schema::paths::InputPath;
use super::Coord;
use crate::codemode::MAX_RESPONSE_BYTES;
use crate::codemode::registrar::functions::get_fields::{VIEWER_FIELDS, connection, fields, refers_to_viewer};
use crate::codemode::registrar::types::schema::{compact_field_signature, input_signature};
use apollo_compiler::Schema;
use apollo_compiler::ast::{FieldDefinition, InputValueDefinition, OperationType, Value};
use apollo_compiler::collections::{HashMap, HashSet, IndexMap, IndexSet};
use apollo_compiler::schema::{EnumType, ExtendedType, InputObjectType, UnionType};
use std::cell::{OnceCell, RefCell};
use std::fmt::{Display, Write};

#[derive(Clone)]
struct Edge<'a> {
  owner: &'a str,
  field: apollo_compiler::Node<FieldDefinition>,
  signature: OnceCell<String>,
  priority: (bool, bool, bool, u8),
}

impl Edge<'_> {
  // Prefix fitting revisits the same signatures, including potentially long argument defaults.
  fn signature(&self) -> &str {
    self.signature.get_or_init(|| {
      let mut text = compact_field_signature(&self.field);
      if self.field.directives.has("deprecated") {
        text.push_str(" @deprecated");
      }
      text
    })
  }
}

const ROOTS: [(OperationType, &str); 3] = [
  (OperationType::Query, "Query"),
  (OperationType::Mutation, "Mutation"),
  (OperationType::Subscription, "Subscription"),
];

pub(super) struct Focus<'a> {
  pub question: &'a str,
  pub ranked: &'a [&'a str],
  pub count: usize,
  pub hint: Option<&'a InputPath<'a>>,
}

/// Largest prefix of `keys` whose excerpt fits in `max_bytes`. When even the first key is too big, the
/// first root field that fits restarts the prefix, keeping only keys still reachable without the skipped
/// ones. Empty when nothing fits.
pub(super) fn fit(
  schema: &Schema,
  operation: OperationType,
  keys: &[Coord<'_>],
  max_bytes: usize,
  Focus {
    question,
    ranked,
    count,
    hint,
  }: Focus<'_>,
) -> String {
  let Some(root) = schema.root_operation(operation) else {
    return String::new();
  };
  let requested: Vec<_> = ranked
    .iter()
    .take(count)
    .filter_map(|key| key.split_once('.'))
    .collect();
  // Mutations with the same return type can have opposite effects.
  let pinned =
    operation == OperationType::Mutation || count > 1 && keys.first().is_some_and(|key| requested.contains(key));
  let mut edges: Vec<Edge<'_>> = keys
    .iter()
    .filter_map(|&(owner, name)| {
      let (owner, ty) = schema.types.get_key_value(owner)?;
      let field = fields(ty)?.get(name)?.node.clone();
      Some(Edge {
        owner: owner.as_str(),
        field,
        signature: OnceCell::new(),
        priority: Default::default(),
      })
    })
    .collect();
  let coordinates = question.split_whitespace().all(|word| word.contains('.'));
  if operation == OperationType::Query && !coordinates {
    prioritize_roots(schema, root.as_str(), &mut edges, ranked, question);
  }
  let empty = HashMap::default();
  let mut excerpt = Excerpt {
    schema,
    root: root.as_str(),
    budget: max_bytes,
    keys,
    terms: input_terms(question),
    question,
    inputs: hint.map_or(&empty, |h| &h.steps),
    mode: InputMode::Relevant,
    depths: OnceCell::new(),
    focused_depths: OnceCell::new(),
    enum_cache: Default::default(),
  };
  // Reserve the first round of requested paths before optional input fields.
  let requested_len = requested
    .iter()
    .filter_map(|target| keys.iter().position(|key| key == target))
    .max()
    .map_or(1, |i| i + 1);
  // Try to fit a result field alongside a command before spending bytes on optional inputs.
  let min = if requested_len == 1
    && operation != OperationType::Query
    && edges
      .get(1)
      .is_some_and(|e| e.owner != root.as_str() && e.owner == edges[0].field.ty.inner_named_type().as_str())
  {
    2
  } else {
    requested_len
  };
  // On large slices, keep secondary signatures short so their result fields still fit.
  if edges.len() >= 640 && !(coordinates || count == 1 && super::graph::precise_lookup(question, ranked)) {
    for edge in edges
      .iter_mut()
      .skip(min.max(224))
      .filter(|e| e.field.arguments.len() >= 4)
    {
      let keep = |arg: &apollo_compiler::Node<InputValueDefinition>| {
        arg.is_required()
          || matches!(arg.name.as_str(), "first" | "limit" | "id" | "query" | "filter")
          || excerpt.terms.contains(&arg.name.to_ascii_lowercase())
      };
      if !edge.field.arguments.iter().all(keep) {
        edge.field.make_mut().arguments.retain(keep);
      }
    }
  }
  if let Some(sdl) = excerpt.preferred(&edges, min) {
    return sdl;
  }
  // A shorter entry point to the same type can keep a path intact without dropping arguments.
  if min > 1
    && !pinned
    && let Some((i, _)) = edges
      .iter()
      .enumerate()
      .skip(min)
      .filter(|(_, e)| {
        e.owner == excerpt.root
          && e.field.ty.inner_named_type() == edges[0].field.ty.inner_named_type()
          && !e.field.directives.has("deprecated")
      })
      .min_by_key(|(_, e)| e.signature().len())
  {
    edges.swap(0, i);
    if let Some(sdl) = excerpt.preferred(&edges, min) {
      return sdl;
    }
    edges.swap(0, i);
  }
  // Only shorten the leading path if the requested field or a usable @oneOf would be lost.
  if !requested.is_empty() {
    let target = hint.and_then(|h| Some((h.coordinate.split_once('.')?, h.argument?)));
    for (keep_common, keep_target) in [(true, true), (false, true), (false, false)] {
      let mut changed = false;
      for edge in edges.iter_mut().take(min) {
        let argument = target
          .filter(|&(field, _)| field == (edge.owner, edge.field.name.as_str()))
          .map(|(_, a)| a);
        let retain = |a: &apollo_compiler::Node<InputValueDefinition>| {
          a.is_required()
            || keep_target && argument == Some(a.name.as_str())
            || keep_common
              && (excerpt.terms.contains(&a.name.to_ascii_lowercase())
                || a.default_value.is_none()
                  && (a.ty.inner_named_type().as_str() == "ID"
                    || matches!(a.name.as_str(), "first" | "after" | "id" | "ids" | "limit")))
        };
        if !edge.field.arguments.iter().all(retain) {
          edge.field.make_mut().arguments.retain(retain);
          edge.signature.take();
          changed = true;
        }
      }
      if changed && let Some(sdl) = excerpt.preferred(&edges, min) {
        return sdl;
      }
    }
  }
  // Once optional arguments are gone, try the shortest legal literal before leaving an enum bare.
  excerpt.mode = InputMode::Shortest;
  if let Some(sdl) = excerpt.largest(&edges, min) {
    return sdl;
  }
  if min > requested_len
    && let Some(sdl) = excerpt.largest(&edges, requested_len)
  {
    return sdl;
  }
  excerpt.mode = InputMode::Required;
  if let Some(sdl) = excerpt.largest(&edges, min) {
    return sdl;
  }
  // Prefer a complete path from another entry point over a partial first path.
  let shorter = (1..edges.len())
    .filter(|&start| {
      let edge = &edges[start];
      edge.owner == excerpt.root && (!pinned || requested.contains(&(edge.owner, edge.field.name.as_str())))
    })
    .find(|&start| excerpt.render(&edges[start..=start], EnumPolicy::All).is_some())
    .map(|start| reachable(schema, excerpt.root, &edges, start));
  if let Some(alternate) = &shorter {
    let end = requested.iter().try_fold(1, |min, key| {
      let pos = alternate
        .iter()
        .position(|edge| (edge.owner, edge.field.name.as_str()) == *key)?;
      Some(min.max(pos + 1))
    });
    if let Some(end) = end
      && let Some(sdl) = excerpt.largest(alternate, end)
    {
      return sdl;
    }
  }
  excerpt
    .largest(&edges, 1)
    .or_else(|| excerpt.largest(shorter.as_deref()?, 1))
    .unwrap_or_default()
}

/// A short path can begin with a generic ID lookup. Show named and well-supported entry points first.
fn prioritize_roots(schema: &Schema, root: &str, edges: &mut [Edge<'_>], ranked: &[&str], question: &str) {
  let words: Vec<_> = words(question).collect();
  let personal = words.iter().any(|w| refers_to_viewer(w));
  // One or two words often name a single field. Keep its ranked path unless a root matches exactly.
  if words.len() <= 2 && !personal {
    let literal = words.concat();
    for e in edges.iter_mut().filter(|e| e.owner == root) {
      e.priority.1 = e.field.name.eq_ignore_ascii_case(&literal);
    }
    return;
  }
  let mut names: HashSet<_> = words.iter().map(|w| w.to_string()).collect();
  names.extend(words.windows(2).map(|p| p.concat()));
  let mut hits = IndexMap::<_, u8>::default();
  for key in ranked.iter().take(50) {
    if let Some((owner, _)) = key.split_once('.') {
      *hits.entry(owner).or_default() += 1;
    }
  }
  for e in edges.iter_mut().filter(|e| e.owner == root) {
    let ty = e.field.ty.inner_named_type().as_str();
    let item = connection(schema, ty).map_or(ty, |c| c.item);
    let key = e.field.name.as_str();
    e.priority = (
      personal && VIEWER_FIELDS.contains(&key),
      words.first().is_some_and(|w| w.eq_ignore_ascii_case(key)),
      names.contains(&key.to_ascii_lowercase()),
      hits.get(item).copied().unwrap_or_default().min(5),
    );
  }
}

/// Keys whose owner is the root, the output of an earlier kept key, or a possible type of one.
fn reachable<'a>(schema: &'a Schema, root: &'a str, edges: &[Edge<'a>], start: usize) -> Vec<Edge<'a>> {
  let mut keep = super::graph::reachable(schema, root);
  // Earlier non-root fields may be reachable again through this lighter entry point.
  let earlier = edges[..start].iter().filter(|edge| edge.owner != root);
  let (mut kept, rest): (Vec<_>, Vec<_>) = std::iter::once(&edges[start])
    .chain(earlier)
    .chain(&edges[start + 1..])
    .partition(|e| keep((e.owner, e.field.name.as_str()), false));
  // Under a tight budget, keep concrete fields ahead of their broader interface declarations.
  kept.extend(
    rest
      .into_iter()
      .filter(|e| keep((e.owner, e.field.name.as_str()), true)),
  );
  kept.into_iter().cloned().collect()
}

fn words(question: &str) -> impl Iterator<Item = &str> {
  question
    .split(|c: char| !c.is_ascii_alphanumeric())
    .filter(|s| !s.is_empty())
}

/// Match a field like `dueDate` or `issue` when the question says “due date” or “issues”.
fn input_terms(question: &str) -> HashSet<String> {
  let mut terms = HashSet::default();
  // Match both snake_case arguments and folded enum values alongside a field name.
  for name in question.split_ascii_whitespace().filter(|w| w.contains('_')) {
    terms.insert(name.to_owned());
    terms.insert(name.replace('_', ""));
  }
  let mut previous = "";
  for word in words(question) {
    if word.len() >= 3 && word != "and" {
      terms.insert(word.to_owned());
      if let Some(singular) = word.strip_suffix('s') {
        terms.insert(singular.to_owned());
      }
    }
    if !previous.is_empty() {
      terms.insert(format!("{previous}{word}"));
    }
    match word {
      "i" | "my" | "mine" => terms.extend(["user", "isme"].map(str::to_owned)),
      "active" | "open" | "closed" | "inactive" | "pending" | "completed" => {
        terms.extend(["state", "status"].map(str::to_owned));
      }
      _ => {}
    }
    previous = word;
  }
  terms
}

enum InputMode {
  Relevant,
  Focused,
  OneChoice,
  Shortest,
  Required,
}

/// Keep required enum choices separate from the values referenced by retained defaults.
#[derive(Default)]
struct InputLiterals<'a> {
  defaults: IndexMap<&'a str, IndexSet<&'a str>>,
  required_enums: HashSet<&'a str>,
  policy: EnumPolicy,
}

#[derive(Default, Clone, Copy)]
enum EnumPolicy {
  #[default]
  All,
  ShortenRequired,
  ShortenAll,
}

/// Prefix fitting can revisit a large enum many times. Its named alternatives and
/// preferred literal only depend on the question and whether the shortest form is needed.
struct EnumChoices<'a> {
  primary: Option<&'a str>,
  named: Vec<&'a str>,
}

impl<'a> EnumChoices<'a> {
  fn find(e: &'a EnumType, terms: &HashSet<String>, question: &str, shortest: bool) -> Self {
    let mut best = None;
    let mut named = Vec::new();
    for (key, value) in &e.values {
      let folded = key.to_ascii_lowercase().replace('_', "");
      // A literal such as NOT_YET_PAID can span more words than input_terms combines.
      let exact = folded
        .bytes()
        .eq(question.bytes().filter(|&c| c != b'_' && !c.is_ascii_whitespace()));
      let matched = exact || terms.contains(&folded);
      if matched {
        named.push(key.as_str());
      }
      // Preferred modes already tried named values. Give a required enum
      // a legal literal even if a matching name alone would exceed the budget.
      let rank = (
        shortest.then_some(key.len()),
        !matched,
        value.directives.has("deprecated"),
        !exact,
      );
      if best.is_none_or(|(prior, _)| rank < prior) {
        best = Some((rank, key.as_str()));
      }
    }
    Self {
      primary: best.map(|(_, key)| key),
      named,
    }
  }
}

struct Excerpt<'a> {
  schema: &'a Schema,
  root: &'a str,
  budget: usize,
  keys: &'a [Coord<'a>],
  terms: HashSet<String>,
  question: &'a str,
  inputs: &'a HashMap<&'a str, &'a str>,
  mode: InputMode,
  depths: OnceCell<IndexMap<&'a str, usize>>,
  focused_depths: OnceCell<IndexMap<&'a str, usize>>,
  enum_cache: RefCell<HashMap<(&'a str, bool), EnumChoices<'a>>>,
}

/// Minimum finite nesting depth for each input. A normal input needs all its required
/// fields, a oneOf needs one choice, and lists can always terminate at [].
fn input_depths<'s>(schema: &'s Schema, selected: &HashMap<&str, &str>) -> IndexMap<&'s str, usize> {
  let mut depths = IndexMap::default();
  let mut remaining = HashMap::default();
  let mut parents: HashMap<_, Vec<_>> = HashMap::default();
  for input in schema.types.values().filter_map(ExtendedType::as_input_object) {
    let name = input.name.as_str();
    let choice = input.directives.has("oneOf");
    let branch = selected.get(name).copied();
    let mut count = 0;
    for field in input
      .fields
      .values()
      .filter(|f| f.is_required() || choice && branch.is_none_or(|key| f.name == key))
    {
      let target = field.ty.inner_named_type().as_str();
      if !field.ty.is_list() && !schema.types[target].is_leaf() {
        parents.entry(target).or_default().push(name);
        count += 1;
      }
    }
    if choice {
      count = usize::from(count == if branch.is_some() { 1 } else { input.fields.len() });
    }
    if count == 0 {
      depths.insert(name, 1);
    } else {
      remaining.insert(name, count);
    }
  }
  let mut i = 0;
  while let Some((&name, &depth)) = depths.get_index(i) {
    i += 1;
    for parent in parents.get(name).into_iter().flatten() {
      if let Some(count) = remaining.get_mut(parent) {
        *count -= 1;
        if *count == 0 {
          depths.insert(*parent, depth + 1);
          remaining.remove(parent);
        }
      }
    }
  }
  depths
}

impl<'a> Excerpt<'a> {
  // Try a small, usable input projection before accepting a bare stub.
  fn preferred(&mut self, edges: &[Edge<'a>], min: usize) -> Option<String> {
    for mode in [InputMode::Relevant, InputMode::Focused, InputMode::OneChoice] {
      if !self.inputs.is_empty() && matches!(mode, InputMode::OneChoice) {
        continue;
      }
      // Try the requested predicate and union path before falling back to stubs.
      if matches!(mode, InputMode::Focused)
        && self.inputs.is_empty()
        && (min == 1
          || !edges
            .iter()
            .take(min)
            .any(|e| self.schema.types[e.field.ty.inner_named_type()].is_union()))
      {
        continue;
      }
      self.mode = mode;
      if let Some(sdl) = self.largest(edges, min) {
        return Some(sdl);
      }
    }
    None
  }

  fn largest(&self, edges: &[Edge<'a>], min: usize) -> Option<String> {
    let (end, full) = self.prefix(edges, min, EnumPolicy::All);
    if end < edges.len()
      && matches!(self.mode, InputMode::Relevant | InputMode::Focused)
      && self.enum_cache.borrow().values().any(|v| v.named.len() > 1)
    {
      // A later field can turn an optional enum into a required one that needs
      // only one value. Bound that non-monotone case between two monotone fits,
      // then check just the gap, longest first.
      let (ceiling, _) = self.prefix(edges, end + 1, EnumPolicy::ShortenAll);
      for n in (end + 1..=ceiling).rev() {
        if let Some(brief) = self.render(&edges[..n], EnumPolicy::ShortenRequired) {
          return Some(brief);
        }
      }
    }
    full
  }

  fn prefix(&self, edges: &[Edge<'a>], min: usize, policy: EnumPolicy) -> (usize, Option<String>) {
    // Even fields on a type we already declared cost a space plus their signature.
    // Use that lower bound to avoid rebuilding prefixes that cannot possibly fit.
    let count = |edges: &[Edge<'_>], room: usize| {
      let mut size = 0;
      edges
        .iter()
        .take_while(|e| {
          size += 1 + e.signature().len();
          size <= room
        })
        .count()
    };
    let (mut lo, mut hi, mut best) = (min - 1, count(edges, self.budget), None);
    while lo < hi {
      // Once a prefix fits, most of the remaining space goes to field signatures.
      // Probe closer to the tightened ceiling, still removing a fixed fraction on every miss.
      let mid = if best.is_some() {
        hi - (hi - lo) / 4
      } else {
        lo + (hi - lo).div_ceil(2)
      };
      match self.render(&edges[..mid], policy) {
        Some(sdl) => {
          hi = mid + count(&edges[mid..hi], self.budget - sdl.len());
          (lo, best) = (mid, Some(sdl));
        }
        None => hi = mid - 1,
      }
    }
    (lo, best)
  }

  /// `None` as soon as the excerpt exceeds the budget.
  fn render(&self, edges: &[Edge<'a>], policy: EnumPolicy) -> Option<String> {
    let mut kept: IndexMap<&str, Vec<&Edge<'_>>> = IndexMap::default();
    let mut types: IndexSet<&str> = IndexSet::default();
    let mut literals = InputLiterals {
      policy,
      ..Default::default()
    };
    types.insert(self.root);
    for edge in edges {
      let (owner, field) = (edge.owner, &edge.field);
      types.insert(owner);
      types.insert(field.ty.inner_named_type().as_str());
      for arg in &field.arguments {
        self.include(arg, &mut types, &mut literals, false);
      }
      kept.entry(owner).or_default().push(edge);
    }
    // Change display order only. Each budget still fits the same reachable paths.
    if let Some(roots) = kept.get_mut(self.root) {
      roots.sort_by_key(|e| std::cmp::Reverse(e.priority));
    }
    self.close(&mut types, &mut literals, &kept);

    let mut out = String::new();
    self.declaration(&mut out, &types);
    for &name in &types {
      let Some(ty) = self.schema.types.get(name).filter(|t| !t.is_built_in()) else {
        continue;
      };
      self.definition(
        &mut out,
        name,
        ty,
        &types,
        &literals,
        kept.get(name).map_or(&[], Vec::as_slice),
      );
      out.push('\n');
      if out.len() > self.budget {
        return None;
      }
    }
    // A standalone slice must fit the execute response even after JSON escapes string defaults.
    if serde_json::to_vec(&out).ok()?.len() + r#"{"logs":[],"result":}"#.len() > MAX_RESPONSE_BYTES {
      return None;
    }
    Some(out)
  }

  /// Keep literal dependencies even when optional input fields and large enums are abbreviated.
  /// Each input object's own defaults are queued once, including on recursive input types.
  fn include<'b>(
    &'b self,
    field: &'b InputValueDefinition,
    types: &mut IndexSet<&'b str>,
    literals: &mut InputLiterals<'b>,
    choice: bool,
  ) {
    let name = field.ty.inner_named_type().as_str();
    types.insert(name);
    if (choice || field.is_required()) && self.schema.types[name].is_enum() {
      literals.required_enums.insert(name);
    }
    let Some(value @ (Value::Object(_) | Value::List(_) | Value::Enum(_))) = field.default_value.as_deref() else {
      return;
    };
    let mut pending = vec![(field, value)];
    while let Some((field, value)) = pending.pop() {
      let name = field.ty.inner_named_type().as_str();
      types.insert(name);
      match value {
        Value::Enum(variant) => {
          literals.defaults.entry(name).or_default().insert(variant.as_str());
        }
        Value::List(items) => pending.extend(items.iter().map(|item| (field, item.as_ref()))),
        Value::Object(entries) => {
          let ExtendedType::InputObject(input) = &self.schema.types[name] else {
            continue;
          };
          let keys = literals.defaults.entry(name).or_insert_with(|| {
            input
              .fields
              .values()
              .filter_map(|f| {
                pending.push((f, f.default_value.as_deref()?));
                Some(f.name.as_str())
              })
              .collect()
          });
          for (key, item) in entries {
            if let Some(f) = input.fields.get(key) {
              keys.insert(key.as_str());
              pending.push((f, item));
            }
          }
        }
        _ => {}
      }
    }
  }

  fn inputs<'b>(
    &self,
    input: &'b InputObjectType,
    defaults: Option<&IndexSet<&str>>,
  ) -> impl Iterator<Item = &'b InputValueDefinition> {
    let one_of = input.directives.has("oneOf");
    let selected = self.inputs.get(input.name.as_str()).copied();
    // A narrower recursive oneOf must still have a terminating choice.
    let focused = matches!(self.mode, InputMode::Focused)
      && selected.is_some()
      && (!one_of
        || self
          .focused_depths
          .get_or_init(|| input_depths(self.schema, self.inputs))
          .contains_key(input.name.as_str()));
    let choice = if one_of && matches!(self.mode, InputMode::OneChoice | InputMode::Shortest) {
      let depths = self
        .depths
        .get_or_init(|| input_depths(self.schema, &HashMap::default()));
      let depth = depths.get(input.name.as_str()).copied().unwrap_or(0);
      input
        .fields
        .values()
        .filter(|f| {
          let target = f.ty.inner_named_type().as_str();
          f.ty.is_list() || self.schema.types[target].is_leaf() || depths.get(target).is_some_and(|&d| d < depth)
        })
        .min_by_key(|f| {
          let ty = &self.schema.types[f.ty.inner_named_type()];
          (
            f.directives.has("deprecated"),
            !ty.is_leaf(),
            matches!(ty, ExtendedType::Enum(_)),
            f.ty.inner_named_type() != &input.name,
            !ty.is_built_in(),
            ty.as_input_object().map_or(0, |t| t.fields.len()),
            f.name.len(),
          )
        })
        .map(|f| &f.name)
    } else {
      None
    };
    input
      .fields
      .values()
      .filter(move |field| {
        if field.is_required() || defaults.is_some_and(|keys| keys.contains(field.name.as_str())) {
          return true;
        }
        let (InputMode::Relevant | InputMode::Focused) = &self.mode else {
          return choice == Some(&field.name);
        };
        let name = field.name.as_str();
        if focused {
          return selected == Some(name);
        }
        let leaf = self.schema.types[field.ty.inner_named_type()].is_leaf();
        // Preserve common comparison operators, even on wide predicates, and the
        // nested discriminator and display name of a small classification filter.
        one_of
          || leaf
            && (input.fields.len() <= 12 || matches!(name, "eq" | "neq" | "in" | "null" | "eqIgnoreCase" | "contains"))
          || input.fields.len() <= 12
            && matches!(name, "name" | "type")
            && input.fields.contains_key("name")
            && input.fields.contains_key("type")
          || selected == Some(name)
          || self.terms.contains(&name.to_ascii_lowercase())
      })
      .map(|field| field.as_ref())
  }

  /// Keep input dependencies and union declarations for every selected path.
  fn close<'b>(
    &'b self,
    types: &mut IndexSet<&'b str>,
    literals: &mut InputLiterals<'b>,
    kept: &IndexMap<&str, Vec<&Edge<'_>>>,
  ) {
    let mut i = 0;
    while let Some(&name) = types.get_index(i) {
      i += 1;
      match self.schema.types.get(name) {
        Some(ExtendedType::Union(u))
          if matches!(
            self.mode,
            InputMode::Focused | InputMode::Shortest | InputMode::Required
          ) =>
        {
          self.union_members(u, types, kept)
        }
        Some(ExtendedType::Union(u)) => types.extend(u.members.iter().map(|m| m.as_str())),
        Some(ExtendedType::InputObject(input)) => {
          for field in self.inputs(input, None) {
            self.include(field, types, literals, input.directives.has("oneOf"));
          }
        }
        _ => {}
      }
    }
  }

  fn union_members<'b>(
    &'b self,
    u: &'b UnionType,
    types: &mut IndexSet<&'b str>,
    kept: &IndexMap<&str, Vec<&Edge<'_>>>,
  ) {
    // Keep one stable member across all prefixes to preserve monotone fitting.
    let first = self
      .keys
      .iter()
      .find_map(|&(owner, _)| u.members.get(owner))
      .or_else(|| u.members.iter().min_by_key(|m| m.len()));
    types.extend(first.map(|m| m.as_str()));
    // An interface field may have narrower return types on different members.
    let mut witnesses = HashSet::default();
    for member in first.into_iter().chain(&u.members) {
      let object = self.schema.get_object(member).expect("union member");
      for base in &object.implements_interfaces {
        for edge in kept.get(base.as_str()).into_iter().flatten() {
          let field = &edge.field.name;
          let result = object.fields[field].ty.inner_named_type();
          if witnesses.insert((base, field, result)) {
            types.insert(member.as_str());
          }
        }
      }
    }
  }

  /// Declare roots unless the default type names already imply exactly the schema's roots, so a kept
  /// type that happens to be called `Mutation` is not read as one.
  fn declaration(&self, out: &mut String, types: &IndexSet<&str>) {
    let implied = ROOTS.iter().all(|&(op, default)| {
      let real = self.schema.root_operation(op).map(|r| r.as_str());
      let shown = real.filter(|r| types.contains(r));
      shown.is_none_or(|r| r == default) && (!types.contains(default) || real == Some(default))
    });
    if implied {
      return;
    }
    out.push_str("schema {");
    for (op, _) in ROOTS {
      if let Some(real) = self.schema.root_operation(op).filter(|r| types.contains(r.as_str())) {
        let _ = write!(out, " {op}: {real}");
      }
    }
    out.push_str(" }\n");
  }

  fn definition(
    &self,
    out: &mut String,
    name: &str,
    ty: &'a ExtendedType,
    types: &IndexSet<&str>,
    literals: &InputLiterals<'_>,
    kept: &[&Edge<'_>],
  ) {
    let defaults = literals.defaults.get(name);
    match ty {
      ExtendedType::Scalar(_) => {
        let _ = write!(out, "scalar {name}");
      }
      ExtendedType::Union(u) => {
        let _ = write!(out, "union {name} =");
        let members = u.members.iter().filter(|m| types.contains(m.as_str()));
        for (i, member) in members.enumerate() {
          out.push_str(if i == 0 { " " } else { " | " });
          out.push_str(member.as_str());
        }
      }
      ExtendedType::Enum(e) => {
        let _ = write!(out, "enum {name}");
        let needed = literals.required_enums.contains(name) && !matches!(self.mode, InputMode::Required);
        let limit = if needed {
          self.budget.min(1024)
        } else {
          (self.budget / 3).min(400)
        };
        let requested = self.inputs.get(name).copied();
        if matches!(self.mode, InputMode::Focused) && requested.is_some() {
          let mut variants = defaults.cloned().unwrap_or_default();
          variants.extend(requested);
          body(out, variants);
        } else if matches!(self.mode, InputMode::Relevant | InputMode::Focused) && enum_fits(e, name, limit) {
          body(out, e.values.keys());
        } else {
          let mut variants = defaults.cloned().unwrap_or_default();
          let named = matches!(self.mode, InputMode::Relevant | InputMode::Focused);
          if needed || named {
            let shortest = matches!(self.mode, InputMode::Shortest);
            let mut cache = self.enum_cache.borrow_mut();
            let choices = cache
              .entry((e.name.as_str(), shortest))
              .or_insert_with(|| EnumChoices::find(e, &self.terms, self.question, shortest));
            let shorten = match literals.policy {
              EnumPolicy::All => false,
              EnumPolicy::ShortenRequired => needed,
              EnumPolicy::ShortenAll => true,
            };
            if needed || shorten && !choices.named.is_empty() {
              variants.extend(requested.filter(|_| !shortest).or(choices.primary));
            }
            if named && !shorten {
              variants.extend(choices.named.iter().copied());
            }
          }
          body(out, variants);
        }
      }
      ExtendedType::InputObject(input) => {
        let _ = write!(out, "input {name}");
        if input.directives.has("oneOf") {
          out.push_str(" @oneOf");
        }
        body(out, self.inputs(input, defaults).map(input_signature));
      }
      ExtendedType::Object(_) | ExtendedType::Interface(_) => {
        let (keyword, bases) = match ty {
          ExtendedType::Object(o) => ("type", &o.implements_interfaces),
          ExtendedType::Interface(i) => ("interface", &i.implements_interfaces),
          _ => unreachable!(),
        };
        let _ = write!(out, "{keyword} {name}");
        let bases = bases.iter().filter(|b| types.contains(b.as_str()));
        for (i, base) in bases.enumerate() {
          out.push_str(if i == 0 { " implements " } else { " & " });
          out.push_str(base.as_str());
        }
        body(out, kept.iter().map(|edge| edge.signature()));
      }
    }
  }
}

/// Whether `enum Name { ... }` with every value fits in `limit` bytes, without rendering it.
fn enum_fits(e: &EnumType, name: &str, limit: usize) -> bool {
  let mut size = "enum  { }".len() + name.len();
  e.values.keys().all(|value| {
    size += value.len() + 1;
    size <= limit
  }) && size <= limit
}

fn body<T: Display>(out: &mut String, lines: impl IntoIterator<Item = T>) {
  let mut lines = lines.into_iter().peekable();
  if lines.peek().is_none() {
    return;
  }
  out.push_str(" {");
  for line in lines {
    let _ = write!(out, " {line}");
  }
  out.push_str(" }");
}

#[cfg(test)]
mod tests {
  use super::*;
  use apollo_compiler::ast::Document;

  fn fit_hits(
    schema: &Schema,
    operation: OperationType,
    keys: &[Coord<'_>],
    max_bytes: usize,
    question: &str,
    ranked: &[&str],
    count: usize,
  ) -> String {
    super::fit(
      schema,
      operation,
      keys,
      max_bytes,
      Focus {
        question,
        ranked,
        count,
        hint: None,
      },
    )
  }

  fn fit(schema: &Schema, operation: OperationType, keys: &[Coord<'_>], max_bytes: usize) -> String {
    fit_hits(schema, operation, keys, max_bytes, "", &[], 0)
  }

  const SDL: &str = r#"
    schema { query: Root mutation: Mutation }
    scalar Date
    interface Node { id: ID! }
    interface Named implements Node { id: ID! name: String }
    type Hotel implements Node & Named { id: ID! name: String opened: Date rooms(filter: RoomFilter, first: Int = 10): [Room!]! }
    type Room { id: ID! kind: Kind price: Float }
    enum Kind { SINGLE DOUBLE }
    union Result = Hotel | Room
    input RoomFilter { range: Range! nested: RoomFilter note: String = "x" }
    input Range { from: Date! to: Date }
    type Root { hotel(id: ID!): Hotel search(q: String = "a"): [Result!]! node(id: ID!): Node }
    type Mutation { book(id: ID!): Room }
  "#;

  fn schema() -> Schema {
    parse(SDL)
  }

  fn parse(sdl: &str) -> Schema {
    Schema::parse_and_validate(sdl, "test.graphql").unwrap().into_inner()
  }

  const KEYS: &[Coord<'static>] = &[
    ("Root", "hotel"),
    ("Hotel", "rooms"),
    ("Room", "kind"),
    ("Hotel", "opened"),
    ("Root", "search"),
  ];

  #[test]
  fn renders_parseable_excerpt_with_dependencies() {
    let sdl = fit(&schema(), OperationType::Query, KEYS, 16_000);
    assert_eq!(
      sdl,
      r#"schema { query: Root }
type Root { hotel(id:ID!):Hotel search(q:String = "a"):[Result!]! }
type Hotel { rooms(filter:RoomFilter first:Int = 10):[Room!]! opened:Date }
type Room { kind:Kind }
input RoomFilter { range: Range! note: String = "x" }
enum Kind { SINGLE DOUBLE }
scalar Date
union Result = Hotel | Room
input Range { from: Date! to: Date }
"#
    );
    Document::parse(&sdl, "excerpt.graphql").unwrap();
  }

  #[test]
  fn preserves_whitespace_and_punctuation_in_default_values() {
    let schema = parse(r#"type Query { item(id: ID!, text: String = "Café: one, two = 3"): String }"#);
    let sdl = fit(&schema, OperationType::Query, &[("Query", "item")], 1_000);
    assert!(
      sdl.contains(r#"item(id:ID! text:String = "Café: one, two = 3"):String"#),
      "{sdl}"
    );
    Schema::parse_and_validate(&sdl, "excerpt.graphql").unwrap();
  }

  #[test]
  fn retains_explicit_and_implicit_defaults_in_recursive_input_lists() {
    let extras: String = (0..14).map(|n| format!(" extra{n}: Int")).collect();
    let variants: String = (0..50).map(|n| format!(" OPTIONAL_{n}")).collect();
    let schema = parse(&format!(
      r#"type Query {{ items(filters:[Filter!]! = [{{region: "España 🗺", next: {{colors: [RED, BLUE]}}}}, {{}}]):Int }}
         input Filter {{ region:String next:Filter colors:[Color!] = [GREEN] {extras} }}
         enum Color {{ RED GREEN BLUE {variants} }}"#
    ));
    let keys = &[("Query", "items")];
    let full = fit(&schema, OperationType::Query, keys, 16_000);
    for text in [
      "region: String",
      "next: Filter",
      "colors: [Color!] = [GREEN]",
      "España 🗺",
    ] {
      assert!(full.contains(text), "{full}");
    }
    assert!(!full.contains("extra0") && !full.contains("OPTIONAL_0"), "{full}");
    let projected = parse(&full);
    let ExtendedType::Enum(colors) = &projected.types["Color"] else {
      panic!()
    };
    for variant in ["RED", "GREEN", "BLUE"] {
      assert!(colors.values.contains_key(variant), "{full}");
    }
    for budget in 1..=full.len() {
      let sdl = fit_hits(&schema, OperationType::Query, keys, budget, "", &["Query.items"], 1);
      assert!(sdl.len() <= budget);
      if !sdl.is_empty() {
        parse(&sdl);
        assert!(sdl == full || sdl == "type Query { items:Int }\n", "{budget}: {sdl}");
      }
    }
  }

  #[test]
  fn keeps_default_enum_variants_reached_from_retained_input_fields() {
    let schema = parse(
      "type Query { items(filter: Filter!): Int } input Filter { color: Color! = RED } enum Color { RED BLUE ORANGE MAGENTA GREEN YELLOW }",
    );
    let sdl = fit(&schema, OperationType::Query, &[("Query", "items")], 100);
    assert!(sdl.contains("enum Color { RED }"), "{sdl}");
    parse(&sdl);
  }

  #[test]
  fn keeps_retained_interfaces_and_default_roots() {
    let keys = [("Mutation", "book"), ("Hotel", "id"), ("Named", "name")];
    let sdl = fit(&schema(), OperationType::Mutation, &keys, 16_000);
    assert!(!sdl.contains("schema {"));
    assert!(sdl.contains("type Hotel implements Named { id:ID! }"), "{sdl}");
    assert!(sdl.contains("interface Named { name:String }"), "{sdl}");
    Document::parse(&sdl, "excerpt.graphql").unwrap();
  }

  #[test]
  fn declares_roots_when_a_kept_type_has_another_roots_default_name() {
    let schema = parse("schema { query: Query } type Query { m: Mutation } type Mutation { x: Int }");
    let sdl = fit(&schema, OperationType::Query, &[("Query", "m")], 16_000);
    assert_eq!(
      sdl,
      "schema { query: Query }\ntype Query { m:Mutation }\ntype Mutation\n"
    );
    // A real mutation root reached from the query root is implied by its name.
    let schema = parse("type Query { m: Mutation } type Mutation { x: Int }");
    let sdl = fit(&schema, OperationType::Query, &[("Query", "m")], 16_000);
    assert!(sdl.starts_with("type Query {"), "{sdl}");
    // Every shown root is declared once any root needs declaring.
    let schema = parse(&format!("{SDL} extend type Room {{ root: Root }}"));
    let sdl = fit(
      &schema,
      OperationType::Mutation,
      &[("Mutation", "book"), ("Room", "root")],
      16_000,
    );
    assert!(sdl.starts_with("schema { query: Root mutation: Mutation }\n"), "{sdl}");
  }

  #[test]
  fn falls_back_to_the_next_root_field_that_fits_without_disconnected_types() {
    let heavy = "x".repeat(200);
    let schema = parse(&format!(
      r#"type Query {{ heavy(arg: String = "{heavy}"): Hotel light: Int }} type Hotel {{ name: String }}"#
    ));
    let keys = [("Query", "heavy"), ("Hotel", "name"), ("Query", "light")];
    let sdl = fit(&schema, OperationType::Query, &keys, 100);
    assert_eq!(sdl, "type Query { light:Int }\n");
    assert_eq!(fit(&schema, OperationType::Query, &keys[..2], 100), "");
  }

  #[test]
  fn fallback_uses_only_the_return_types_of_the_retained_route() {
    for light in ["Vendor", "Orchard", "Farm"] {
      let schema = parse(&format!(
        r#"type Query {{ heavy(arg:String = "{}"):Vendor light:{light} }}
           interface Vendor {{ goods: Product }}
           interface Orchard implements Vendor {{ goods: Apple harvest: Int }}
           type Farm implements Orchard & Vendor {{ goods: Apple harvest: Int }}
           type Store implements Vendor {{ goods: Pear open: Boolean }}
           interface Product {{ id: ID! }}
           type Apple implements Product {{ id: ID! }}
           type Pear implements Product {{ id: ID! ripeness: Int }}"#,
        "x".repeat(500)
      ));
      let keys = [
        ("Query", "heavy"),
        ("Orchard", "harvest"),
        ("Vendor", "goods"),
        ("Apple", "id"),
        ("Store", "open"),
        ("Pear", "ripeness"),
        ("Query", "light"),
        ("Farm", "harvest"),
      ];
      let sdl = fit(&schema, OperationType::Query, &keys, 400);
      assert!(
        sdl.contains("interface Orchard implements Vendor { harvest:Int }")
          && sdl.contains("goods:Product")
          && sdl.contains("type Apple implements Product { id:ID! }"),
        "{sdl}"
      );
      assert_eq!(sdl.contains("open:Boolean"), light == "Vendor", "{sdl}");
      assert_eq!(sdl.contains("ripeness:Int"), light == "Vendor", "{sdl}");
      if light != "Vendor" {
        let short = fit(&schema, OperationType::Query, &keys, 110);
        assert!(
          short
            .lines()
            .any(|line| line.starts_with("type Farm ") && line.contains("harvest:Int")),
          "{short}"
        );
      }
    }
  }

  #[test]
  fn a_complete_alternative_beats_a_partial_initial_path() {
    let schema = parse(
      "type Query { expensiveInventoryLookup(required: ID!): Product quick: Result }
       type Product { wholesalePrice:Float } union Result = Product | Box type Box { count:Int }",
    );
    let keys = [
      ("Query", "expensiveInventoryLookup"),
      ("Product", "wholesalePrice"),
      ("Query", "quick"),
    ];
    for budget in 91..=105 {
      let sdl = fit_hits(
        &schema,
        OperationType::Query,
        &keys,
        budget,
        "wholesale price",
        &["Product.wholesalePrice"],
        1,
      );
      assert!(sdl.contains("wholesalePrice:Float"), "{budget} {sdl}");
    }
  }

  #[test]
  fn compact_unions_keep_witnesses_with_different_return_types() {
    let schema = parse(
      "type Query { find:Directory }
       union Directory = Farm | Orchard | Vineyard | Nursery
       interface Seller { goods:Product }
       type Farm implements Seller { goods:Apple }
       type Orchard implements Seller { goods:Pear }
       type Vineyard implements Seller { goods:Apple }
       type Nursery implements Seller { goods:Pear }
       interface Product { id:ID! }
       type Apple implements Product { id:ID! color:String }
       type Pear implements Product { id:ID! price:Int }",
    );
    let keys = [
      ("Query", "find"),
      ("Seller", "goods"),
      ("Apple", "color"),
      ("Pear", "price"),
    ];
    let sdl = fit_hits(
      &schema,
      OperationType::Query,
      &keys,
      275,
      "pear price",
      &["Pear.price"],
      1,
    );
    assert!(sdl.contains("union Directory = Farm | Orchard\n"), "{sdl}");
    assert!(sdl.contains("color:String") && sdl.contains("price:Int"), "{sdl}");
    Document::parse(&sdl, "compact.graphql").unwrap();
  }

  #[test]
  fn a_wide_input_alone_does_not_abbreviate_the_union() {
    let schema = parse(&format!(
      r#"type Query {{ find(f:Filter):Result }} input Filter {{ text:String = "{}" }}
         union Result = First | Second type First {{ id:ID }} type Second {{ id:ID }}"#,
      "x".repeat(500)
    ));
    for budget in [95, 180] {
      let sdl = fit_hits(
        &schema,
        OperationType::Query,
        &[("Query", "find")],
        budget,
        "find",
        &["Query.find"],
        1,
      );
      assert!(sdl.contains("union Result = First | Second"), "{sdl}");
    }
  }

  #[test]
  fn large_enums_become_stubs_so_two_intents_fit() {
    let values: String = (0..30).map(|n| format!(" C{n:02}")).collect();
    let schema = parse(&format!(
      "type Query {{ hotels(country: Country): Hotel license: License }} type Hotel {{ name: String }} \
       type License {{ spdx: String }} enum Country {{{values} }}"
    ));
    let keys = [
      ("Query", "hotels"),
      ("Hotel", "name"),
      ("Query", "license"),
      ("License", "spdx"),
    ];
    let sdl = fit(&schema, OperationType::Query, &keys, 250);
    assert!(sdl.len() <= 250);
    assert!(sdl.contains("\nenum Country\n") && !sdl.contains("C00"), "{sdl}");
    assert!(sdl.contains("name:String") && sdl.contains("spdx:String"), "{sdl}");
    Document::parse(&sdl, "excerpt.graphql").unwrap();
    // The same enum is listed in full when the budget can afford it.
    assert!(fit(&schema, OperationType::Query, &keys, 1_000).contains(" C29 }"));
  }

  #[test]
  fn fits_largest_prefix_within_exact_budget() {
    let schema = schema();
    let full = fit(&schema, OperationType::Query, KEYS, 16_000);
    assert_eq!(fit(&schema, OperationType::Query, KEYS, full.len()), full);
    let smaller = fit(&schema, OperationType::Query, KEYS, full.len() - 1);
    assert!(smaller.len() < full.len() && !smaller.is_empty());
    assert_eq!(smaller, fit(&schema, OperationType::Query, &KEYS[..4], 16_000));
    for budget in 1..=full.len() {
      let sdl = fit(&schema, OperationType::Query, KEYS, budget);
      assert!(sdl.len() <= budget);
      if !sdl.is_empty() {
        Document::parse(&sdl, "excerpt.graphql").unwrap();
      }
    }
  }

  #[test]
  fn reaches_nested_predicates_without_expanding_whole_filter_objects() {
    let schema = parse(
      r#"type Query { trips(filter: TripFilter): [String!]! }
         input TripFilter { user: UserFilter status: StatusFilter dueDate: DateTest city: CityFilter parent: TripFilter }
         input UserFilter { isMe: BooleanTest }
         input BooleanTest { eq: Boolean }
         input StatusFilter { name: TextTest type: TextTest }
         input TextTest {
           eq: String neq: String in: [String] eqIgnoreCase: String contains: String
           a: String b: String c: String d: String e: String f: String g: String h: String
         }
         input DateTest { null: Boolean }
         input CityFilter { name: TextTest }"#,
    );
    let sdl = fit_hits(
      &schema,
      OperationType::Query,
      &[("Query", "trips")],
      2_000,
      "my active trips by due date",
      &[],
      0,
    );
    let partial = Schema::parse_and_validate(&sdl, "excerpt.graphql").unwrap();
    apollo_compiler::ExecutableDocument::parse_and_validate(
      &partial,
      r#"{ trips(filter: {user: {isMe: {eq: true}}, status: {name: {eqIgnoreCase: "Ready"}}, dueDate: {null: false}}) }"#,
      "query.graphql",
    ).unwrap();
    assert!(
      !sdl.contains("parent:") && !sdl.contains("city:") && !sdl.contains(" h:"),
      "{sdl}"
    );
    assert!(super::input_terms("tickets").contains("ticket"));
  }

  #[test]
  fn empty_when_nothing_fits() {
    let schema = schema();
    assert_eq!(fit(&schema, OperationType::Query, &[], 16_000), "");
    assert_eq!(fit(&schema, OperationType::Query, KEYS, 1), "");
    assert_eq!(fit(&schema, OperationType::Subscription, KEYS, 16_000), "");
    assert_eq!(fit(&schema, OperationType::Query, &[("Nope", "x")], 16_000), "");
  }

  #[test]
  fn large_slices_keep_required_and_mentioned_arguments_on_secondary_paths() {
    let filler: String = (0..650).map(|i| format!(" f{i}: Int")).collect();
    let schema = parse(&format!(
      "type Query {{
    top(at: Int!, first: Int, zone: String, orderBy: String): Int
    {filler}
    tail(at: Int!, first: Int, zone: String, orderBy: String): Int
  }}"
    ));
    let members = fields(&schema.types["Query"]).unwrap();
    let keys: Vec<_> = members.keys().map(|k| ("Query", k.as_str())).collect();
    let sdl = fit_hits(&schema, OperationType::Query, &keys, 22000, "zone", &["Query.top"], 1);
    let part = parse(&sdl);
    let fields = fields(&part.types["Query"]).unwrap();
    assert_eq!(fields["top"].arguments.len(), 4);
    let tail = &fields["tail"];
    assert_eq!(
      tail.arguments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
      ["at", "first", "zone"]
    );
  }

  #[test]
  fn a_later_required_argument_keeps_earlier_named_enum_values() {
    let other: String = (0..150).map(|i| format!(" UNUSED_{i}")).collect();
    let schema = parse(&format!(
      "type Query {{ color: Color match(color:Color!):Int }}
          enum Color {{ RED GREEN {other} }}"
    ));
    let keys = [("Query", "color"), ("Query", "match")];
    let display =
      |keys: &[Coord<'_>], budget| fit_hits(&schema, OperationType::Query, keys, budget, "red green", &[], 0);
    let both = display(&keys, 22000);
    let first = display(&keys[..1], 22000);
    assert!(first.contains("RED GREEN"), "{first}");
    assert!(both.contains("RED GREEN"), "{both}");
    assert_eq!(display(&keys, both.len()), both);
    let tight = display(&keys, both.len() - 1);
    assert!(tight.contains("match(color:Color!):Int"), "{tight}");
    assert!(tight.contains("enum Color { RED }"), "{tight}");
    assert_eq!(display(&keys, tight.len()), tight);
    assert_eq!(display(&keys, tight.len() - 1), first);
  }

  #[test]
  fn required_enum_prefers_the_complete_named_value() {
    let other: String = (0..160).map(|i| format!(" UNUSED_{i}")).collect();
    let schema = parse(&format!(
      "type Query {{ read(status: Step!):Int }} enum Step {{ PROGRESS IN_PROGRESS {other} }}"
    ));
    let expected = "type Query { read(status:Step!):Int }\nenum Step { IN_PROGRESS }\n";
    let actual = fit_hits(
      &schema,
      OperationType::Query,
      &[("Query", "read")],
      expected.len(),
      "in progress",
      &[],
      1,
    );
    assert_eq!(actual, expected);
  }

  #[test]
  fn a_required_enum_can_make_a_longer_prefix_fit() {
    let schema = parse(
      "type Query { count:Int size:Int color(c:S):Int contrast(c:S!):Int }
       enum S { RED BRILLIANTULTRAMARINE UNUSED_TO_KEEP_THIS_ENUM_LARGER_THAN_THE_OUTPUT_BUDGET }",
    );
    let keys = [
      ("Query", "count"),
      ("Query", "size"),
      ("Query", "color"),
      ("Query", "contrast"),
    ];
    // Three fields and both optional colors cost more than all four with one
    // representative. A failed three-field probe must not rule out the fourth.
    let expected = "type Query { count:Int size:Int color(c:S):Int contrast(c:S!):Int }\nenum S { RED }\n";
    let display = |keys: &[Coord<'_>]| {
      fit_hits(
        &schema,
        OperationType::Query,
        keys,
        expected.len(),
        "red brilliantultramarine",
        &[],
        0,
      )
    };
    assert_eq!(display(&keys[..3]), "type Query { count:Int size:Int }\n");
    assert_eq!(display(&keys), expected);
  }

  #[test]
  fn named_entry_points_are_shown_first_without_changing_the_slice() {
    let schema = parse(
      "type Query { node(id:ID!):Book book(id:ID!):Book books: [Book] viewer: Reader } type Book { title:String } type Reader { name:String }",
    );
    let keys = [
      ("Query", "node"),
      ("Book", "title"),
      ("Query", "book"),
      ("Query", "books"),
      ("Query", "viewer"),
      ("Reader", "name"),
    ];
    let display = |q| fit_hits(&schema, OperationType::Query, &keys, 1024, q, &["Book.title"], 1);
    let literal = display("Query.node Query.books");
    assert!(literal.starts_with("type Query { node("), "{literal}");
    for (q, field) in [
      ("books and titles", "books:"),
      ("my books", "viewer:"),
      ("book title", "node("),
      ("book title details", "book("),
      ("books", "books:"),
    ] {
      let sdl = display(q);
      assert!(sdl.starts_with(&format!("type Query {{ {field}")), "{sdl}");
      assert_eq!(sdl.len(), literal.len());
    }
  }
}
