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

//! Rank fields per intent, keep their root paths and neighbours, then render the largest prefix that fits.

use super::super::search_schema::{SharedIndex, paths, ranked_fields};
use super::super::{ImplementerIndex, ScriptResult, get_fields::fields, shortest_path::Parents};
use super::request::SliceRequest;
use super::{graph, render};
use crate::codemode::registrar::MAX_SEARCH_LIMIT;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, Map};
use std::rc::Rc;

/// Constrain traversal to explicitly requested fields. Apollo shares the unchanged type nodes.
fn named_view(schema: &Schema, owner: &str, intents: &[String]) -> Option<Schema> {
  let ExtendedType::Object(ty) = schema.types.get(owner)? else {
    return None;
  };
  let prefix = format!("{owner}.");
  let mut selected = ty.clone();
  let object = selected.make_mut();
  object.fields.retain(|name, _| {
    intents
      .iter()
      .any(|s| s.strip_prefix(&prefix).unwrap_or(s) == name.as_str())
  });
  if object.fields.is_empty() {
    return None;
  }
  // An interface route must not reintroduce a field hidden by this view.
  object.implements_interfaces.retain(|base| {
    fields(&schema.types[base.as_str()]).is_some_and(|required| required.keys().all(|k| object.fields.contains_key(k)))
  });
  let mut view = schema.clone();
  view.types.insert(selected.name.clone(), ExtendedType::Object(selected));
  Some(view)
}

/// Resolve bare member names in path order. Reserve the other matching owners for ambiguous names.
fn qualify_members(
  schema: &Schema,
  owners: &Parents<'_>,
  root: &str,
  result: &str,
  branch: usize,
  intents: &mut [String],
) -> Vec<String> {
  let mut others = Vec::new();
  for term in intents {
    if term.contains('.') || term.contains(char::is_whitespace) {
      continue;
    }
    let mut matches = owners
      .keys()
      .copied()
      .filter(|&owner| fields(&schema.types[owner]).is_some_and(|map| map.contains_key(term.as_str())))
      .take(MAX_SEARCH_LIMIT)
      .collect::<Vec<_>>();
    // For "action, item, id", prefer item.id to a receipt's own id.
    if branch > 0
      && matches.first() == Some(&result)
      && matches
        .get(1)
        .is_some_and(|other| owners.get_index_of(*other).is_some_and(|i| i < branch))
      && fields(&schema.types[result]).is_some_and(|f| schema.types[f[term.as_str()].ty.inner_named_type()].is_leaf())
    {
      matches.rotate_left(1);
    }
    if let Some((&first, rest)) = matches.split_first() {
      if first != root {
        others.extend(rest.iter().map(|owner| format!("{owner}.{term}")));
      }
      *term = format!("{first}.{term}");
    }
  }
  others
}

pub(super) fn slice_schema(
  schema: &Rc<Valid<Schema>>,
  index: &SharedIndex,
  intent: Dynamic,
  options: Map,
) -> ScriptResult<String> {
  // Reject bad input and a missing root before the lazy index is built.
  let mut request = SliceRequest::parse(intent, options)?;
  let implementers = index.implementers.as_ref();
  let root = request.root(schema)?;
  // A named command should not turn into a different action on the same payload.
  if request.operation != OperationType::Query {
    for intent in &mut request.intents {
      if let Some(field) = action_name(schema, root, intent) {
        *intent = format!("{root}.{field}");
      }
    }
  }
  // An unrelated mutation or subscription can offer a shortcut to the same result type.
  let count = request.intents.len();
  let scoped = if request.operation != OperationType::Query && count > 1 {
    named_view(schema, root, &request.intents)
  } else {
    None
  };
  // A narrowed view may no longer implement every interface of its unfiltered type.
  let local = ImplementerIndex::new();
  let view_impls = if scoped.is_some() { &local } else { implementers };
  let view: &Schema = scoped.as_ref().unwrap_or(schema);
  let result = scoped
    .as_ref()
    .and_then(|s| fields(&s.types[root]))
    .filter(|m| m.len() == 1)
    .and_then(|m| m.first())
    .map(|(_, def)| def.ty.inner_named_type().as_str());
  // Follow a named relationship on the payload first, keeping other reachable members as fallbacks.
  let branch = result
    .filter(|&name| count > 2 && name != root)
    .and_then(|name| named_view(view, name, &request.intents));
  // Two requested relations may reach the same type. Include both paths in the expansion.
  let several = branch.as_ref().zip(result).is_some_and(|(s, name)| {
    fields(&s.types[name]).is_some_and(|members| {
      members
        .values()
        .filter(|d| !s.types[d.ty.inner_named_type()].is_leaf())
        .nth(1)
        .is_some()
    })
  });
  let branch_impls = ImplementerIndex::new();
  let mut owners = match &branch {
    Some(pruned) => paths::owners(pruned, &branch_impls, root),
    // Only unfiltered queries share a traversal. Keep requested root overrides local to this call.
    None if request.operation == OperationType::Query => index.query_owners(view, root),
    None => paths::owners(view, view_impls, root),
  };
  let mut preferred = 0;
  if branch.is_some() {
    preferred = owners.len();
    for (name, via) in paths::owners(view, view_impls, root) {
      owners.entry(name).or_insert(via);
    }
  }
  let alternatives = result.map_or_else(Vec::new, |name| {
    qualify_members(view, &owners, root, name, preferred, &mut request.intents)
  });
  let phrase = request.intents.join(" ");
  let words = phrase.to_ascii_lowercase();
  let hint = (request.operation == OperationType::Query)
    .then(|| index.input_path(view, &phrase, count))
    .flatten();
  let reachable = |key: &str| {
    graph::edge(view, key).is_some_and(|((owner, _), _)| !owner.starts_with("__") && owners.contains_key(owner))
  };
  // A batch of reachable, literal coordinates needs no text index.
  let described;
  let mut focus = hint.as_ref();
  let (ranked, intent) = if request.intents.iter().all(|key| reachable(key)) {
    (
      request
        .intents
        .iter()
        .chain(&alternatives)
        .map(String::as_str)
        .collect(),
      if several {
        graph::Intent::Text(&words, count)
      } else {
        graph::Intent::Coordinates
      },
    )
  } else {
    // The search index caches reachability for each unfiltered operation root.
    let all;
    let search = if scoped.is_some() {
      all = paths::owners(schema, implementers, root);
      &all
    } else {
      &owners
    };
    let mut hits = ranked_fields(schema, index, request.intents, search)?;
    if let Some(path) = &hint {
      let coordinate = &path.coordinate;
      let named = count == 1 && path.leads(&words, hits.first().copied());
      let keep = if named { 0 } else { 3 };
      if !hits.iter().take(keep).any(|&key| key == coordinate) {
        hits.retain(|key| key != coordinate);
        hits.insert(hits.len().min(keep), coordinate);
      }
    }
    if scoped.is_some() {
      hits.retain(|key| reachable(key));
    }
    if hits.is_empty()
      && request.operation == OperationType::Query
      && let Some(path) = index.documented_path(view, &words)
    {
      described = path;
      focus = Some(&described);
      (vec![described.coordinate.as_str()], graph::Intent::Coordinates)
    } else if hits.is_empty() && count == 1 && request.operation == OperationType::Query {
      (index.alternative_fields(schema, &words)?, graph::Intent::Coordinates)
    } else if count == 1
      && request.operation == OperationType::Query
      && !words.contains('.')
      && graph::precise_lookup(&words, &hits)
      && let Some(flags) = index.flags(view, &words)
    {
      // Keep both interpretations of a collapsed compound without adding unrelated neighbours.
      hits.truncate(1);
      hits.extend(flags.iter().take(MAX_SEARCH_LIMIT - 1).map(String::as_str));
      (hits, graph::Intent::Coordinates)
    } else {
      (hits, graph::Intent::Text(&words, count))
    }
  };
  let schema = view;
  // Route child hits through the requested root even when a sibling sorts first.
  if count > 1 {
    for ((owner, field), to) in ranked
      .iter()
      .take(count)
      .rev()
      .filter_map(|key| graph::edge(schema, key))
    {
      if owner == root
        && to != root
        && let Some(parent) = owners.get_mut(to)
      {
        *parent = (root, Some(field));
      }
    }
  }
  let keys = graph::select(schema, &owners, root, &ranked, view_impls, intent);
  Ok(render::fit(
    schema,
    request.operation,
    &keys,
    request.max_bytes,
    render::Focus {
      question: &words,
      ranked: &ranked,
      count,
      hint: focus,
    },
  ))
}

fn action_name<'s>(schema: &'s Schema, root: &str, term: &str) -> Option<&'s str> {
  let fields = &schema.get_object(root)?.fields;
  if let Some((owner, name)) = term.split_once('.') {
    return fields
      .get_key_value(name)
      .filter(|_| owner == root)
      .map(|(k, _)| k.as_str());
  }
  if let Some((name, _)) = fields.get_key_value(term) {
    return Some(name.as_str());
  }
  let lower = term.to_ascii_lowercase().replace('-', " ");
  let joined: String = lower.split_whitespace().collect();
  let found = fields.keys().find(|k| k.eq_ignore_ascii_case(&joined))?;
  // "Project update" could also refer to updateProject or projectLabelUpdate.
  let ambiguous = fields.keys().any(|k| {
    k != found && {
      let name = k.to_ascii_lowercase();
      lower.split_whitespace().all(|w| name.contains(w))
    }
  });
  (!ambiguous).then_some(found.as_str())
}
