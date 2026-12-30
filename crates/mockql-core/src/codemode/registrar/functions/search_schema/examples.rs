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

use super::super::{ScriptResult, get_fields::fields, options, validate::draft_query};
use super::{
  SharedIndex,
  definition::built,
  paths::{InputPath, Routes},
  request::SearchRequest,
};
use crate::codemode::MAX_RESPONSE_BYTES;
use apollo_compiler::{
  Schema,
  ast::{FieldDefinition, InputValueDefinition, OperationType},
  collections::{HashMap, IndexMap},
  validation::Valid,
};
use rhai::{Array, Dynamic, Map};
use std::rc::Rc;

pub(super) fn query_examples(schema: &Rc<Valid<Schema>>, index: &SharedIndex, intent: Dynamic) -> ScriptResult<Array> {
  let mut intents = options::phrases(intent, "query_examples")?;
  let Some(root) = schema.root_operation(OperationType::Query) else {
    return Ok(vec![]);
  };
  let parents = index.example_routes(schema, root);
  let exact = |s: &String| s.contains('.') && !s.contains(char::is_whitespace);
  // An invalid coordinate should never change the interpretation of independent keywords.
  intents.retain(|s| {
    !exact(s)
      || s.split_once('.').is_some_and(|(ty, name)| {
        parents.contains_key(ty)
          && fields(&schema.types[ty])
            .and_then(|fs| fs.get(name))
            .is_some_and(|f| !f.directives.has("deprecated"))
      })
  });
  if intents.is_empty() {
    return Ok(vec![]);
  }
  let mut links = if intents.iter().all(exact) {
    coordinates(schema, root, &intents).into_iter().collect()
  } else {
    named_selections(schema, index, parents, &intents)
  };
  let (mut keys, mut phrases): (Vec<_>, Vec<_>) = intents.into_iter().partition(exact);
  if !keys.is_empty() && !phrases.is_empty() {
    // A partial suffix match cannot stand in for an explicitly named path.
    links.retain(|l| {
      keys.iter().all(|key| {
        key.split_once('.').is_some_and(|(ty, field)| {
          l.target == ty && l.outputs.contains(&field)
            || l.fields.iter().any(|(name, f, _)| *name == ty && f.name == field)
        })
      })
    });
  }
  let hint = if keys.is_empty() {
    index
      .input_path(schema, &phrases.join(" "), phrases.len())
      .filter(|p| p.argument.is_some())
  } else if let ([key], [phrase]) = (keys.as_slice(), phrases.as_slice())
    && let Some((ty, name)) = key.split_once('.')
    && let Some((owner, _)) = parents.get_key_value(ty)
    && let Ok(f) = schema.type_field(ty, name)
    && !f.directives.has("deprecated")
  {
    super::paths::field_filter(schema, [(owner.as_str(), f.node.as_ref())], phrase)
  } else {
    None
  };
  let mut hints = vec![];
  let scoped = !keys.is_empty() && !phrases.is_empty() && (!links.is_empty() || hint.is_some());
  if scoped {
    // Keep alternative interpretations on the specified path. No lexical search is needed.
    keys.retain(|key| hint.as_ref().is_some_and(|p| *key == p.coordinate));
    hints.extend(hint);
  } else if !phrases.is_empty() {
    SearchRequest::combine(&mut phrases);
    let hits = built(schema, &index.text, "query_examples")?
      .example_fields(&phrases, index, parents, hint.as_ref())
      .map_err(|e| format!("query_examples: {e}"))?;
    if let Some(hint) = hint {
      hints.push(hint)
    }
    for term in &phrases {
      if !hits.is_empty()
        && let Some(path) = index.documented_path(schema, term)
        && path.argument.is_some()
        && hits.contains(&path.coordinate)
      {
        hints.push(path);
      }
    }
    keys.extend(hits);
  }
  let mut candidates = IndexMap::default();
  // If a name is both an argument and an output, anchor the second reading at a different result field.
  for mut link in links {
    for i in 0..link.outputs.len() {
      let key = format!("{}.{}", link.target, link.outputs[i]);
      if !candidates.contains_key(&key) {
        link.outputs.swap(0, i);
        candidates.insert(key, Some(link));
        break;
      }
    }
  }
  if scoped {
    candidates.sort_by_key(|_, link| link.as_ref().map_or(0, |l| l.filters.len()));
  }
  for key in keys {
    candidates.entry(key).or_insert(None);
  }
  let mut remaining = MAX_RESPONSE_BYTES - 64;
  let mut out = Array::new();
  for (key, matched) in &candidates {
    let matched = matched.as_ref();
    let filter = hints.iter().find(|p| &p.coordinate == key);
    let Some(source) = selection(schema, parents, root, key, filter, matched) else {
      continue;
    };
    let Some(limit) = remaining.checked_sub(key.len() + 48) else {
      continue;
    };
    let Ok(query) = draft_query(schema, &source, limit) else {
      continue;
    };
    remaining = limit - query.len();
    out.push(Dynamic::from_map(Map::from_iter([
      ("coordinate".into(), key.as_str().into()),
      ("query".into(), query.into()),
    ])));
    if out.len() == 3 || matched.is_some() && phrases.is_empty() {
      break;
    }
  }
  Ok(out)
}

/// Only write identifiers from the schema, including type conditions along abstract paths.
fn selection(
  schema: &Schema,
  parents: &Routes,
  root: &str,
  key: &str,
  filter: Option<&InputPath>,
  link: Option<&Link>,
) -> Option<String> {
  let (mut owner, field) = key.split_once('.')?;
  let active = |owner: &str, name: &str| {
    let def = fields(schema.types.get(owner)?)?.get(name)?;
    (!def.directives.has("deprecated")).then(|| def.name.to_string())
  };
  let mut path = vec![active(owner, field)?];
  let mut variables = String::new();
  if let Some(link) = link {
    path.extend_from_slice(&link.via);
    owner = link.owner;
  }
  // Group by the field occurrence and argument so sibling input members share one object.
  let filters = link.map_or(&[][..], |l| l.filters.as_slice());
  let mut arguments = IndexMap::<usize, IndexMap<&str, Vec<&InputPath>>>::default();
  let fallback = filter.filter(|_| filters.is_empty()).map(|p| (0, p));
  for (slot, hint) in filters.iter().map(|(i, p)| (*i, p)).chain(fallback) {
    arguments
      .entry(slot)
      .or_default()
      .entry(hint.argument?)
      .or_default()
      .push(hint);
  }
  let mut serial = 0;
  for (slot, args) in arguments {
    path[slot].push('(');
    for (name, hints) in args {
      let (ty, field) = hints[0].coordinate.split_once('.')?;
      let arg = schema.type_field(ty, field).ok()?.argument_by_name(name)?;
      let value = predicate(schema, hints, arg, &mut variables, &mut serial)?;
      path[slot].push_str(&format!("{name}:{value} "));
    }
    path[slot].push(')');
  }
  if let Some(link) = link {
    for name in &link.outputs[1..] {
      path[0].push(' ');
      path[0].push_str(name);
    }
  }
  while owner != root {
    let (parent, step) = parents.get(owner)?;
    path.push(match step {
      Some(name) => active(parent, name)?,
      None => format!("... on {owner}"),
    });
    owner = parent.as_str();
  }
  path.reverse();
  if !variables.is_empty() {
    variables = format!("query({variables})")
  }
  Some(format!("{variables}{{{}{}", path.join("{"), "}".repeat(path.len())))
}

// Fill only the requested predicate and its required siblings. Other arguments are handled by draft_query.
fn predicate<'s>(
  schema: &'s Schema,
  hints: Vec<&InputPath>,
  arg: &'s InputValueDefinition,
  variables: &mut String,
  serial: &mut usize,
) -> Option<String> {
  use std::fmt::Write;
  let mut value = String::new();
  let mut bind = |item: &InputValueDefinition| -> Option<String> {
    *serial += 1;
    let key = format!("${}_{serial}", item.name);
    let ty = &item.ty;
    // A missing nullable variable can silently remove the requested filter.
    let required = if ty.is_non_null() { "" } else { "!" };
    write!(variables, "{key}:{ty}{required} ").ok()?;
    (variables.len() < MAX_RESPONSE_BYTES).then_some(key)
  };
  // An explicit stack keeps deeply nested input graphs off the call stack.
  let mut pending = vec![Some((arg, 0, hints))];
  while let Some(step) = pending.pop() {
    let Some((arg, depth, hints)) = step else {
      value.push('}');
      continue;
    };
    if depth > 0 {
      write!(value, " {}:", arg.name).ok()?;
    }
    if value.len() > MAX_RESPONSE_BYTES {
      return None;
    }
    let ty = arg.ty.inner_named_type();
    let mut children = IndexMap::<&str, Vec<&InputPath>>::default();
    for hint in hints {
      if hint.steps.len() > depth {
        children.entry(*hint.steps.get(ty.as_str())?).or_default().push(hint);
      }
    }
    if children.is_empty() {
      value.push_str(&bind(arg)?);
      continue;
    }
    if schema.types[ty].is_enum() {
      if children.len() != 1 {
        return None;
      }
      value.push_str(children.first()?.0);
      continue;
    }
    let input = schema.get_input_object(ty)?;
    if children.len() > 1 && input.directives.has("oneOf") {
      return None;
    }
    value.push('{');
    for other in input.fields.values() {
      if other.is_required() && !children.contains_key(other.name.as_str()) {
        write!(value, "{}:{} ", other.name, bind(other)?).ok()?;
      }
    }
    pending.push(None);
    for (name, nested) in children.into_iter().rev() {
      pending.push(Some((&input.fields[name], depth + 1, nested)));
    }
  }
  Some(value)
}

struct Link<'s> {
  owner: &'s str,
  target: &'s str,
  via: Vec<String>,
  fields: Vec<(&'s str, &'s FieldDefinition, usize)>,
  leaf: bool,
  outputs: Vec<&'s str>,
  filters: Vec<(usize, InputPath<'s>)>,
}

// Join explicit coordinates only when one path can account for the entire request.
// Work back from a leaf. Self-references follow the order the caller supplied.
fn coordinates<'s>(schema: &'s Schema, root: &str, keys: &[String]) -> Option<Link<'s>> {
  let mut items = vec![];
  for key in keys {
    let (owner, name) = key.split_once('.')?;
    let ty = schema.types.get(owner)?;
    let field = fields(ty)?.get(name)?;
    if field.directives.has("deprecated") {
      return None;
    }
    items.push((ty.name().as_str(), field.node.as_ref()));
  }
  let leaf = |field: &FieldDefinition| schema.types[field.ty.inner_named_type()].is_leaf();
  for (i, &(target, field)) in items.iter().enumerate() {
    if target == root || !leaf(field) {
      continue;
    }
    let mut rest = items.clone();
    rest.remove(i);
    let mut owner = target;
    let mut via: Vec<String> = vec![];
    let mut outputs = vec![field.name.as_str()];
    while !rest.is_empty() {
      if let Some(j) = rest.iter().position(|(ty, f)| *ty == owner && leaf(f)) {
        let name = rest.remove(j).1.name.as_str();
        if let Some(step) = via.last_mut() {
          step.insert_str(0, &format!("{name} "));
        } else if !outputs.contains(&name) {
          outputs.push(name);
        }
        continue;
      }
      let mut tails = HashMap::default();
      tails.insert(owner, (0, owner));
      if let Some(obj) = schema.get_object(owner) {
        for ty in &obj.implements_interfaces {
          tails.insert(ty.as_str(), (0, owner));
        }
      }
      let parent = rest
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(j, (ty, f))| {
          if *ty == root && rest.len() > 1 {
            return None;
          }
          let (_, steps) = bridge(schema, f.ty.inner_named_type(), &tails)?;
          Some((j, steps))
        })
        .min_by_key(|(_, steps)| steps.len());
      let Some((j, steps)) = parent else { break };
      let (ty, f) = rest.remove(j);
      via.extend(steps);
      via.push(f.name.to_string());
      owner = ty;
    }
    if rest.is_empty() {
      return Some(Link {
        owner,
        target,
        via,
        fields: vec![],
        leaf: true,
        outputs,
        filters: vec![],
      });
    }
  }
  None
}

fn member<'s>(schema: &'s Schema, owner: &str, word: &str) -> Option<&'s FieldDefinition> {
  let f = if let Some((ty, name)) = word.split_once('.') {
    if owner != ty {
      return None;
    }
    fields(&schema.types[owner])?.get(name)?
  } else {
    let members = fields(&schema.types[owner])?;
    members
      .get(word)
      .or_else(|| members.values().find(|f| super::paths::matches_name(&f.name, word)))?
  };
  (!f.directives.has("deprecated")).then_some(f.node.as_ref())
}

fn named_selections<'s>(
  schema: &'s Schema,
  index: &SharedIndex,
  parents: &'s Routes,
  phrases: &[String],
) -> Vec<Link<'s>> {
  let exact = |link: &Link, n: usize| link.fields.len() + link.outputs.len() + link.filters.len() == n;
  // Commas and array elements delimit names, even when an input could span them.
  let groups = phrases
    .iter()
    .flat_map(|s| s.split(','))
    .map(|s| {
      s.split_ascii_whitespace()
        .map(|v| v.trim_matches(['?', ':']))
        .collect::<Vec<_>>()
    })
    .collect::<Vec<_>>();
  let words = groups.iter().flatten().copied().collect::<Vec<_>>();
  let mut raw = match_names(schema, index, parents, &words, None);
  if groups.len() > 1 && raw.len() > 2 {
    raw.sort_by_key(|r| r.filters.len());
  }
  let and = |word: &str| word.eq_ignore_ascii_case("and");
  let by = |word: &str| word.eq_ignore_ascii_case("by");
  let connector = words.iter().enumerate().any(|(i, w)| {
    i > 1 && i + 1 < words.len() && and(w)
      || i > 0 && i + 1 < words.len() && by(w) && (*w != "BY" || i + 2 == words.len())
  });
  if !(3..=32).contains(&words.len()) || !connector && raw.iter().any(|r| exact(r, words.len())) {
    return raw;
  }
  let resolve = |names: &[&str], joined: bool, filter| {
    if !(2..=6).contains(&names.len()) || names == words {
      return None;
    }
    let mut revised = match_names(schema, index, parents, names, filter);
    if joined {
      revised.sort_by_key(|r| r.filters.len());
    }
    revised.iter().any(|r| exact(r, names.len())).then_some(revised)
  };
  // Prefer literal names with "and" separating outputs, even if a field itself is called "and".
  let list = |terms: &[&str]| {
    let names = terms
      .iter()
      .enumerate()
      .filter_map(|(i, &w)| (i < 2 || i + 1 == terms.len() || !and(w)).then_some(w))
      .collect::<Vec<_>>();
    (names.len() != terms.len())
      .then(|| resolve(&names, true, None))
      .flatten()
  };
  if let Some(links) = list(&words) {
    return links;
  }
  let combine = |include_inputs| {
    groups
      .iter()
      .flat_map(|g| index.join_names(schema, parents, g, include_inputs))
      .collect::<Vec<_>>()
  };
  // A named output wins over a filter assembled from neighboring words.
  let outputs = combine(false);
  if let Some(links) = list(&outputs).or_else(|| resolve(&outputs, false, None)) {
    return links;
  }
  for terms in [&words, &outputs, &combine(true)] {
    if terms.len() < 2 {
      continue;
    }
    let joined = terms.iter().any(|s| and(s));
    let mut terms = terms.clone();
    if terms.len() > 1
      && matches!(
        terms[0],
        "show" | "Show" | "get" | "Get" | "find" | "Find" | "return" | "Return" | "list" | "List"
      )
      && !and(terms[1])
    {
      terms.remove(0);
    }
    if let Some(i) = terms
      .iter()
      .position(|w| matches!(*w, "for" | "For" | "of" | "Of" | "from" | "From"))
      && i > 0
      && i + 1 < terms.len()
    {
      terms.remove(i);
      terms.rotate_left(i);
    }
    let mut names = vec![];
    let mut filter = None;
    for (i, &term) in terms.iter().enumerate() {
      if term.is_empty() || i > 1 && and(term) && i + 1 < terms.len() {
        continue;
      }
      if i > 0 && i + 1 < terms.len() && !and(terms[i + 1]) {
        if by(term) || term.eq_ignore_ascii_case("with") {
          if by(term) || terms.get(i + 2).is_some_and(|w| w.eq_ignore_ascii_case("set")) {
            filter = Some(names.len());
          }
          continue;
        }
        if filter.is_some() && term.eq_ignore_ascii_case("show") {
          continue;
        }
      }
      if term.eq_ignore_ascii_case("set") && i >= 2 && terms[i - 2].eq_ignore_ascii_case("with") {
        continue;
      }
      names.push(term);
    }
    if let Some(links) = resolve(&names, joined, filter) {
      return links;
    }
  }
  raw
}

fn match_names<'s>(
  schema: &'s Schema,
  index: &SharedIndex,
  parents: &'s Routes,
  words: &[&str],
  filter: Option<usize>,
) -> Vec<Link<'s>> {
  if words.len() < 2 {
    return vec![];
  }
  // The same term can occur in many candidate paths. Resolve each name once.
  let mut by_name = HashMap::default();
  for &word in words.iter().rev().take(6) {
    by_name.entry(word).or_insert_with(|| {
      parents
        .keys()
        .filter_map(|owner| Some((owner.as_str(), member(schema, owner, word)?)))
        .collect::<Vec<_>>()
    });
  }
  let plain = if filter.is_none() {
    relationship(schema, &by_name, words, &[], &[])
  } else {
    None
  };
  if !(3..=6).contains(&words.len()) {
    return plain.into_iter().collect();
  }
  let mut links = Vec::new();
  let fallback = match plain {
    Some(route) if route.fields.len() + 1 == words.len() => {
      links.push(route);
      None
    }
    other => other,
  };
  // Try the full chain before interpreting adjacent leaf names as siblings.
  let mut chains = vec![(words.to_vec(), Vec::new())];
  for (i, &word) in words.iter().enumerate().skip(1) {
    if !index.can_filter(schema, word) {
      continue;
    }
    for k in 0..chains.len() {
      if chains[k].1.len() == 2 {
        continue;
      }
      let (mut path, mut terms) = chains[k].clone();
      let pos = i - terms.len();
      terms.push((path.remove(pos), pos));
      if path.len() >= 2 {
        chains.push((path, terms));
      }
    }
  }
  // A word introduced by "by" or "with … set" belongs in the argument list.
  if let Some(slot) = filter {
    chains.retain(|(_, args)| args.iter().enumerate().any(|(i, (_, pos))| i + pos == slot));
  }
  // Prefer fewer inferred filters. Bound the search to at most six terms and two filters.
  for pair in [false, true] {
    if pair && !links.is_empty() {
      break;
    }
    for n in 0..words.len() - 1 {
      for (chain, filters) in &chains {
        if (filters.len() == 2) != pair || chain.len() < n + 2 || n == 0 && filters.is_empty() {
          continue;
        }
        if chain.iter().any(|w| by_name[*w].is_empty()) {
          continue;
        }
        let (path, extras) = chain.split_at(chain.len() - n);
        if let Some(route) = relationship(schema, &by_name, path, extras, filters) {
          links.push(route);
        }
      }
    }
  }
  if links.is_empty() {
    links.extend(fallback);
  }
  links
}

// Match the longest named suffix, independently of which owners made the ranked page.
fn relationship<'s>(
  schema: &'s Schema,
  by_name: &HashMap<&str, Vec<(&'s str, &'s FieldDefinition)>>,
  words: &[&str],
  extra: &[&str],
  predicates: &[(&str, usize)],
) -> Option<Link<'s>> {
  let (last, before) = words.split_last()?;
  if before.is_empty() {
    return None;
  }
  let mut links = by_name[*last]
    .iter()
    .copied()
    .filter_map(|(owner, f)| {
      let leaf = schema.types[f.ty.inner_named_type()].is_leaf();
      if !leaf && (!extra.is_empty() || !predicates.is_empty()) {
        return None;
      }
      let mut outputs = vec![f.name.as_str()];
      for &name in extra {
        let field = member(schema, owner, name)?;
        if outputs.contains(&field.name.as_str()) || !schema.types[field.ty.inner_named_type()].is_leaf() {
          return None;
        }
        outputs.push(field.name.as_str());
      }
      Some(Link {
        owner,
        target: owner,
        via: vec![],
        fields: vec![],
        filters: vec![],
        outputs,
        leaf,
      })
    })
    .collect::<Vec<_>>();
  // Many implementations of an interface share the same argument definitions.
  let mut filters = HashMap::default();
  let mut supported = |link: &Link<'s>, i: usize| {
    link.fields.iter().any(|&(owner, f, _)| {
      !f.arguments.is_empty()
        && *filters
          .entry((i, f.arguments.as_slice()))
          .or_insert_with(|| super::paths::field_filter(schema, [(owner, f)], predicates[i].0).is_some())
    })
  };
  for (n, word) in before.iter().rev().take(4).enumerate() {
    // Keep one route per return type and subset of supported filters (at most four).
    // A parent may supply either missing filter on a union or interface branch.
    let mut groups = vec![HashMap::default(); 1 << predicates.len()];
    for (i, link) in links.iter().enumerate() {
      let mut mask = 0;
      if links.len() > 1 {
        for j in 0..predicates.len() {
          if supported(link, j) {
            mask |= 1 << j;
          }
        }
      }
      // Prefer a field on the declared return type to a refinement that covers only one implementation.
      groups[mask].insert(link.owner, (i, link.owner));
      if let Some(object) = schema.get_object(link.owner) {
        for name in &object.implements_interfaces {
          groups[mask].entry(name.as_str()).or_insert((i, link.owner));
        }
      }
    }
    let mut joined = vec![];
    for tails in groups.iter().rev().filter(|m| !m.is_empty()) {
      let mut targets = HashMap::default();
      for &(owner, f) in &by_name[*word] {
        let target = f.ty.inner_named_type().as_str();
        let Some((i, steps)) = targets.entry(target).or_insert_with(|| bridge(schema, target, tails)) else {
          continue;
        };
        let tail = &links[*i];
        let mut via = tail.via.clone();
        via.extend_from_slice(steps);
        via.push(f.name.to_string());
        let mut fields = tail.fields.clone();
        fields.push((owner, f, via.len()));
        joined.push(Link {
          owner,
          target: tail.target,
          leaf: tail.leaf,
          filters: vec![],
          outputs: tail.outputs.clone(),
          via,
          fields,
        });
      }
    }
    if joined.is_empty() {
      if n == 0 || !predicates.is_empty() || !extra.is_empty() {
        return None;
      }
      break;
    }
    links = joined;
  }
  if !predicates.is_empty() {
    links.sort_by_key(|r| r.via.len());
    if predicates.len() > 1 && links.len() > 1 {
      links.retain(|link| (0..predicates.len()).all(|i| supported(link, i)));
    }
    for &(term, pos) in predicates {
      let count = links.first()?.fields.len();
      let steps = (0..count).rev().cycle().skip(pos.min(count) - 1).take(count);
      // A single clue after a relationship names its step. Grouped and trailing clues
      // can refer to any step, so prefer a direct argument over a deeper input path.
      let adjacent = pos <= count && predicates.iter().filter(|p| p.1 == pos).count() == 1;
      let mut candidates = links
        .iter()
        .enumerate()
        .flat_map(|(i, link)| steps.clone().map(move |step| (i, step, link.fields[step])));
      let find = |local: bool| {
        super::paths::field_filter(
          schema,
          candidates
            .clone()
            .filter(|(_, step, _)| !local || *step + pos == count)
            .map(|(_, _, (ty, f, _))| (ty, f)),
          term,
        )
      };
      let filter = if adjacent {
        find(true).or_else(|| find(false))
      } else {
        find(false)
      }?;
      let (ty, key) = filter.coordinate.split_once('.')?;
      let (i, _, (_, _, slot)) = candidates.find(|(_, _, (owner, f, _))| *owner == ty && f.name == key)?;
      links.swap(0, i);
      links.truncate(1);
      links[0].filters.push((slot, filter));
    }
    return links.pop();
  }
  // A scalar or enum answers the request directly. A composite still needs a selection.
  links.into_iter().min_by_key(|link| !link.leaf)
}

fn bridge(schema: &Schema, target: &str, tails: &HashMap<&str, (usize, &str)>) -> Option<(usize, Vec<String>)> {
  let refine = |ty: &str| {
    if let Some(&(i, owner)) = tails.get(ty) {
      if owner == ty {
        return Some((i, vec![]));
      }
      return Some((i, vec![format!("... on {owner}")]));
    }
    schema.types[ty].as_union()?.members.iter().find_map(|member| {
      tails
        .get(member.as_str())
        .map(|&(i, _)| (i, vec![format!("... on {member}")]))
    })
  };
  if let Some(direct) = refine(target) {
    return Some(direct);
  }
  let through = |ty: &str| {
    let members = fields(&schema.types[ty])?;
    let named = ty.ends_with("Connection");
    if !named && !members.contains_key("pageInfo") {
      return None;
    }
    let items = |name: &str| {
      let f = members.get(name)?;
      (f.ty.is_list() && !f.directives.has("deprecated")).then(|| f.ty.inner_named_type().as_str())
    };
    if let Some((i, mut steps)) = items("nodes").and_then(refine) {
      steps.push("nodes".into());
      return Some((i, steps));
    }
    if let Some(edge) = items("edges")
      && let Ok(node) = schema.type_field(edge, "node")
      && !node.directives.has("deprecated")
      && let Some((i, mut steps)) = refine(node.ty.inner_named_type())
    {
      steps.extend(["node".into(), "edges".into()]);
      return Some((i, steps));
    }
    // Some connection types expose a single, differently named list.
    let mut lists = members
      .values()
      .filter(|f| f.ty.is_list() && !f.directives.has("deprecated"));
    let list = lists.next()?;
    if !named || lists.next().is_some() {
      return None;
    }
    let (i, mut steps) = refine(list.ty.inner_named_type())?;
    steps.push(list.name.to_string());
    Some((i, steps))
  };
  if let Some(union) = schema.types[target].as_union() {
    return union.members.iter().find_map(|member| {
      let (i, mut steps) = through(member)?;
      steps.push(format!("... on {member}"));
      Some((i, steps))
    });
  }
  through(target)
}
