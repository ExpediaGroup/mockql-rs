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

//! Share query reachability and input paths between field lookup and SDL excerpts.

use super::super::{
  ImplementerIndex,
  get_fields::fields,
  shortest_path::{Goal, Parents, predecessors},
};
use super::{SharedIndex, is_stop_word};
use apollo_compiler::{
  Name, Node, Schema,
  ast::{FieldDefinition, OperationType},
  collections::{HashMap, IndexMap, IndexSet},
  schema::ExtendedType,
};

pub(in super::super) fn owners<'s>(
  schema: &'s Schema,
  implementers: &'s ImplementerIndex,
  root: &'s str,
) -> Parents<'s> {
  let mut parents = predecessors(schema, implementers, root, Goal::Slice);
  // Prefer a direct lookup by name to an incidental list that happens to sort first.
  let roots = fields(&schema.types[root]).expect("operation root");
  for (name, def) in roots {
    let target = def.ty.inner_named_type().as_str();
    if target == root || def.directives.has("deprecated") {
      continue;
    }
    if let Some((from, via)) = parents.get_mut(target)
      && *from == root
      && (name.eq_ignore_ascii_case(target) && !def.ty.is_list()
        || via.is_some_and(|old| roots[old].directives.has("deprecated")))
    {
      *via = Some(name.as_str());
    }
  }
  add_interfaces(schema, &mut parents);
  parents
}

fn add_interfaces<'s>(schema: &'s Schema, parents: &mut Parents<'s>) {
  // An interface is also reachable through a concrete witness. Only add these terminal
  // refinements after traversal: they must not make unrelated implementers reachable.
  let mut i = 0;
  while let Some((&owner, _)) = parents.get_index(i) {
    i += 1;
    if let ExtendedType::Object(obj) = &schema.types[owner] {
      for interface in &obj.implements_interfaces {
        parents.entry(interface.as_str()).or_insert((owner, None));
      }
    }
  }
}

pub(in super::super) struct InputPath<'s> {
  pub coordinate: String,
  pub argument: Option<&'s str>,
  // At most one field per input type, ending at a member or an enum literal.
  pub steps: HashMap<&'s str, &'s str>,
}

impl InputPath<'_> {
  /// A field plus its filter resolves both clues, unless the whole phrase spells a member.
  pub(in super::super) fn leads(&self, phrase: &str, first: Option<&str>) -> bool {
    let Some((a, b)) = super::index::word_pair(phrase) else {
      return false;
    };
    let Some((_, field)) = self.coordinate.split_once('.') else {
      return false;
    };
    if !field.eq_ignore_ascii_case(a) && !field.eq_ignore_ascii_case(b) {
      return false;
    }
    first.is_none_or(|hit| {
      let key = normalized(phrase);
      normalized(hit) != key && hit.split_once('.').is_none_or(|(_, name)| normalized(name) != key)
    })
  }
}

pub(super) type Routes = IndexMap<Name, (Name, Option<Name>)>;

fn cache(schema: &Schema, parents: Parents<'_>) -> Routes {
  parents
    .into_iter()
    .map(|(name, (parent, field))| {
      let owner = &schema.types[parent];
      let via = field.map(|key| fields(owner).expect("field owner")[key].name.clone());
      (schema.types[name].name().clone(), (owner.name().clone(), via))
    })
    .collect()
}

impl SharedIndex {
  pub(super) fn example_routes(&self, schema: &Schema, root: &str) -> &Routes {
    self.examples.get_or_init(|| {
      let mut parents = predecessors(schema, &self.implementers, root, Goal::Examples);
      add_interfaces(schema, &mut parents);
      cache(schema, parents)
    })
  }

  fn query_paths(&self, schema: &Schema, root: &str) -> &Routes {
    self
      .paths
      .get_or_init(|| cache(schema, owners(schema, &self.implementers, root)))
  }

  pub(in super::super) fn query_owners<'s>(&'s self, schema: &Schema, root: &str) -> Parents<'s> {
    self
      .query_paths(schema, root)
      .iter()
      .map(|(name, (parent, field))| (name.as_str(), (parent.as_str(), field.as_deref())))
      .collect()
  }

  fn inputs(&self, schema: &Schema) -> Option<&Inputs> {
    let root = schema.root_operation(OperationType::Query)?;
    Some(
      self
        .inputs
        .get_or_init(|| Inputs::build(schema, self.example_routes(schema, root))),
    )
  }

  pub(in super::super) fn flags(&self, schema: &Schema, word: &str) -> Option<&[String]> {
    self.inputs(schema)?.flags.get(word).map(Vec::as_slice)
  }

  // Restore spaces only at word boundaries in declared output and input names.
  pub(super) fn join_names<'s>(
    &'s self,
    schema: &Schema,
    parents: &Routes,
    mut words: &[&'s str],
    include_inputs: bool,
  ) -> Vec<&'s str> {
    let compounds = self.compounds.get_or_init(|| {
      let mut out = HashMap::default();
      let mut add = |name: &Name, output| {
        let spaced = super::index::split_identifiers(name).replace('_', " ");
        if spaced.contains(' ') {
          out.entry(spaced.to_ascii_lowercase()).or_insert(output);
        }
      };
      for owner in parents.keys() {
        for field in fields(&schema.types[owner]).into_iter().flat_map(|f| f.values()) {
          if !field.directives.has("deprecated") {
            add(&field.name, true);
          }
        }
      }
      if let Some(inputs) = self.inputs(schema) {
        for name in inputs.names.values().flatten() {
          add(name, false);
        }
      }
      out
    });
    let mut out = Vec::new();
    while !words.is_empty() {
      let (n, key) = (2..=words.len().min(12))
        .rev()
        .find_map(|n| {
          let (key, output) = compounds.get_key_value(&words[..n].join(" ").to_ascii_lowercase())?;
          (*output || include_inputs).then_some((n, key.as_str()))
        })
        .unwrap_or((1, words[0]));
      out.push(key);
      words = &words[n..];
    }
    out
  }

  pub(super) fn can_filter(&self, schema: &Schema, name: &str) -> bool {
    self
      .inputs(schema)
      .is_some_and(|inputs| inputs.names.contains_key(&normalized(name)))
  }

  /// Find a short input path for a keyword that names a predicate or an enum literal.
  pub(in super::super) fn input_path<'s>(
    &'s self,
    schema: &'s Schema,
    words: &str,
    count: usize,
  ) -> Option<InputPath<'s>> {
    if words.len() < 3
      || !words
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b.is_ascii_whitespace())
    {
      return None;
    }
    let mut parts = words.split_ascii_whitespace();
    if parts.clone().nth(3).is_some() {
      return None;
    }
    let inputs = self.inputs(schema)?;
    if count == 1
      && let Some(path) = inputs.predicate(schema, words, None)
    {
      return Some(path);
    }
    // A second keyword can name the field that accepts this filter.
    let (Some(first), Some(second), None) = (parts.next(), parts.next(), parts.next()) else {
      return None;
    };
    inputs
      .predicate(schema, second, Some(first))
      .or_else(|| inputs.predicate(schema, first, Some(second)))
  }
}

/// Candidate filters and related Boolean fields on active query paths.
#[derive(Default)]
pub(super) struct Inputs {
  sources: Vec<(Name, Node<FieldDefinition>)>,
  names: HashMap<String, IndexSet<Name>>,
  docs: Vec<(Name, Name, Node<str>)>,
  flags: HashMap<String, Vec<String>>,
}

fn normalized(name: &str) -> String {
  name
    .bytes()
    .filter(u8::is_ascii_alphanumeric)
    .map(|b| char::from(b.to_ascii_lowercase()))
    .collect()
}

impl Inputs {
  fn build(schema: &Schema, paths: &Routes) -> Self {
    let mut hints = Self::default();
    let mut note = |name: &Name| {
      hints.names.entry(normalized(name)).or_default().insert(name.clone());
    };
    let mut pending = IndexSet::default();
    // Prefer a compact path through active fields if two owners accept the same input.
    let mut costs = HashMap::default();
    let mut active = Vec::new();
    for (name, (parent, via)) in paths {
      let (depth, bytes): (usize, usize) = costs.get(parent).copied().unwrap_or_default();
      let cost = (depth + 1, bytes + name.len() + via.as_ref().map_or(0, |n| n.len()));
      costs.insert(name, cost);
      active.push((cost, name));
    }
    active.sort_by_key(|&(cost, _)| cost);
    for (_, owner) in active {
      for field in fields(&schema.types[owner]).into_iter().flat_map(|f| f.values()) {
        if field.directives.has("deprecated") {
          continue;
        }
        if field.ty.inner_named_type() == "Boolean"
          && let Some(stem) = ["is", "has", "can"].iter().find_map(|p| field.name.strip_prefix(p))
          && stem.starts_with(char::is_uppercase)
        {
          hints
            .flags
            .entry(stem.to_ascii_lowercase())
            .or_default()
            .push(format!("{owner}.{}", field.name));
        }
        if !field.arguments.is_empty() || schema.types[field.ty.inner_named_type()].is_enum() {
          if schema.types[field.ty.inner_named_type()].is_enum() {
            pending.insert(field.ty.inner_named_type().clone());
          }
          for arg in &field.arguments {
            if !arg.directives.has("deprecated") {
              note(&arg.name);
              pending.insert(arg.ty.inner_named_type().clone());
            }
          }
          hints.sources.push((owner.clone(), field.node.clone()));
        }
      }
    }
    // Retired and mutation-only members must not shadow an unambiguous query clue.
    let mut cursor = 0;
    while let Some(owner) = pending.get_index(cursor).cloned() {
      cursor += 1;
      let mut remember = |key: &Name, description: &Option<Node<str>>| {
        note(key);
        if let Some(doc) = description {
          hints.docs.push((owner.clone(), key.clone(), doc.clone()));
        }
      };
      match &schema.types[&owner] {
        ExtendedType::InputObject(input) => {
          for (key, field) in &input.fields {
            if !field.directives.has("deprecated") {
              remember(key, &field.description);
              pending.insert(field.ty.inner_named_type().clone());
            }
          }
        }
        ExtendedType::Enum(e) => {
          for (key, value) in &e.values {
            if !value.directives.has("deprecated") {
              remember(key, &value.description);
            }
          }
        }
        _ => {}
      }
    }
    hints
  }

  fn predicate<'s>(&'s self, schema: &'s Schema, word: &str, on: Option<&str>) -> Option<InputPath<'s>> {
    let folded = normalized(word);
    let names = self.names.get(&folded)?;
    // Only interpret short predicates such as "id" or "q" with a field and exact spelling.
    if folded.len() < 3 {
      on?;
      return self.find(schema, on, |_, key| key == word);
    }
    // Try an exact spelling before inferring a folded match on a different field.
    if names.len() > 1 {
      let best = names
        .iter()
        .find(|n| n.as_str() == word)
        .or_else(|| names.iter().find(|n| n.eq_ignore_ascii_case(word)));
      if let Some(literal) = best
        && let Some(hit) = self.find(schema, on, |_, n| n == literal.as_str())
      {
        return Some(hit);
      }
    }
    self.find(schema, on, |_, name| names.contains(name))
  }
  fn find<'s>(
    &'s self,
    schema: &'s Schema,
    on: Option<&str>,
    named: impl Fn(Option<&str>, &str) -> bool,
  ) -> Option<InputPath<'s>> {
    let exact = on.filter(|&key| self.sources.iter().any(|(_, f)| f.name == key));
    let sources = self
      .sources
      .iter()
      .filter(|(_, f)| {
        exact.map_or_else(
          || on.is_none_or(|k| f.name.eq_ignore_ascii_case(k)),
          |key| f.name == key,
        )
      })
      .map(|(owner, f)| (owner.as_str(), f.as_ref()));
    Self::walk(schema, sources, named)
  }

  fn walk<'s>(
    schema: &'s Schema,
    sources: impl IntoIterator<Item = (&'s str, &'s FieldDefinition)>,
    named: impl Fn(Option<&str>, &str) -> bool,
  ) -> Option<InputPath<'s>> {
    let mut pending = IndexMap::default();
    let mut outputs = IndexMap::default();
    for (owner, field) in sources {
      let name = &field.name;
      let result = field.ty.inner_named_type().as_str();
      if schema.types[result].is_enum() {
        outputs.entry(result).or_insert((owner, name.as_str()));
      }
      for arg in &field.arguments {
        let ty = arg.ty.inner_named_type().as_str();
        if arg.directives.has("deprecated") {
          continue;
        }
        if named(None, &arg.name) {
          return Some(InputPath {
            coordinate: format!("{owner}.{name}"),
            argument: Some(&arg.name),
            steps: HashMap::default(),
          });
        }
        if !schema.types[ty].is_scalar() {
          pending
            .entry(ty)
            .or_insert(((owner, name.as_str()), arg.name.as_str(), None));
        }
      }
    }
    let value = |e: &'s apollo_compiler::schema::EnumType| {
      e.values
        .iter()
        .find(|(key, v)| !v.directives.has("deprecated") && named(Some(&e.name), key))
        .map(|(k, _)| k.as_str())
    };
    let mut cursor = 0;
    while let Some((&ty, &(field, argument, _))) = pending.get_index(cursor) {
      cursor += 1;
      let mut steps = HashMap::default();
      match &schema.types[ty] {
        ExtendedType::Enum(e) => {
          let Some(name) = value(e) else {
            continue;
          };
          steps.insert(ty, name);
        }
        ExtendedType::InputObject(input) => {
          for (key, f) in &input.fields {
            if f.directives.has("deprecated") {
              continue;
            }
            if named(Some(ty), key) {
              steps.insert(ty, key.as_str());
              break;
            }
            let target = f.ty.inner_named_type().as_str();
            if !schema.types[target].is_scalar() {
              pending
                .entry(target)
                .or_insert((field, argument, Some((ty, key.as_str()))));
            }
          }
          if steps.is_empty() {
            continue;
          }
        }
        _ => continue,
      }
      let mut current = ty;
      while let Some((parent, field)) = pending[current].2 {
        steps.insert(parent, field);
        current = parent;
      }
      return Some(InputPath {
        coordinate: format!("{}.{}", field.0, field.1),
        argument: Some(argument),
        steps,
      });
    }
    // A keyword can also be an enum value returned by an output field.
    outputs.into_iter().find_map(|(ty, (owner, key))| {
      let literal = value(schema.types[ty].as_enum()?)?;
      Some(InputPath {
        coordinate: format!("{owner}.{key}"),
        argument: None,
        steps: [(ty, literal)].into_iter().collect(),
      })
    })
  }
}
impl SharedIndex {
  /// Use a whole word in documentation only when it identifies one argument owner or input member.
  pub(in super::super) fn documented_path<'s>(&'s self, schema: &'s Schema, word: &str) -> Option<InputPath<'s>> {
    if word.len() < 4 || !word.bytes().all(|b| b.is_ascii_alphabetic()) || is_stop_word(&word.to_ascii_lowercase()) {
      return None;
    }
    let mentions = |text: &str| {
      text
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case(word))
    };
    let inputs = self.inputs(schema)?;
    let mut found = None;
    for (owner, field) in &inputs.sources {
      let mut matches = field
        .arguments
        .iter()
        .filter(|a| !a.directives.has("deprecated") && a.description.as_deref().is_some_and(mentions));
      if let Some(arg) = matches.next() {
        if found.is_some() {
          return None;
        }
        found = Some(InputPath {
          coordinate: format!("{owner}.{}", field.name),
          argument: matches.next().is_none().then_some(arg.name.as_str()),
          steps: HashMap::default(),
        });
      }
    }
    if found.is_some() {
      return found;
    }
    let mut docs = inputs.docs.iter().filter(|(_, _, text)| mentions(text));
    let (owner, key, _) = docs.next()?;
    if docs.next().is_some() {
      return None;
    }
    inputs.find(schema, None, |ty, k| ty == Some(owner.as_str()) && k == key.as_str())
  }
}

// Resolve spaced spellings on the actual owner. Order.taxTotal and Item.tax_total may coexist.
pub(super) fn matches_name(name: &str, word: &str) -> bool {
  if word.contains(' ') {
    name
      .bytes()
      .filter(|b| *b != b'_')
      .map(|b| b.to_ascii_lowercase())
      .eq(word.bytes().filter(|b| *b != b' '))
  } else {
    name.eq_ignore_ascii_case(word)
  }
}

pub(super) fn field_filter<'s>(
  schema: &'s Schema,
  fields: impl IntoIterator<Item = (&'s str, &'s FieldDefinition)> + Clone,
  word: &str,
) -> Option<InputPath<'s>> {
  // Prefer an exact spelling when a schema declares e.g. both ID and id.
  let find = |exact| {
    Inputs::walk(schema, fields.clone(), |_, key| {
      if exact { key == word } else { matches_name(key, word) }
    })
    .filter(|p| p.argument.is_some())
  };
  find(true).or_else(|| if word.len() < 3 { None } else { find(false) })
}
