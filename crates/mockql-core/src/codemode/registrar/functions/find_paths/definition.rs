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

use super::super::{ImplementerIndex, ScriptResult, follow_fields, get_fields::fields};
use super::request::{self, Request, Target};
use apollo_compiler::Name;
use apollo_compiler::Schema;
use apollo_compiler::collections::HashMap;
use apollo_compiler::schema::{ExtendedType, Implementers};
use rhai::{Array, Dynamic, Map};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

const MAX_STATES: usize = 5_000;
const MAX_SCANS: usize = 100_000;

#[derive(Default)]
struct Budget {
  states: usize,
  scans: usize,
  exhausted: bool,
}

impl Budget {
  fn state(&mut self) -> bool {
    self.states += 1;
    self.exhausted |= self.states > MAX_STATES;
    !self.exhausted
  }

  fn scan(&mut self) -> bool {
    self.scans += 1;
    self.exhausted |= self.scans > MAX_SCANS;
    !self.exhausted
  }
}

// Derived Ord is the deterministic step order: fields before conditions, then names.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Step<'a> {
  Field(&'a str),
  Condition(&'a str),
}

// Declaration order drives heap priority: lower-bound total steps, fewer type
// conditions, then deterministic step order.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
struct State<'a> {
  estimate: usize,
  conditions: usize,
  steps: Vec<Step<'a>>,
  depth: usize,
  current: &'a str,
  visited: Vec<&'a str>,
}

impl<'a> State<'a> {
  fn child(&self, step: Step<'a>, current: &'a str, rest: usize) -> Self {
    let field = usize::from(matches!(step, Step::Field(_)));
    let depth = self.depth + field;
    let conditions = self.conditions + 1 - field;
    let mut steps = self.steps.clone();
    steps.push(step);
    let mut visited = self.visited.clone();
    visited.push(current);
    Self {
      estimate: depth + conditions + rest,
      conditions,
      steps,
      depth,
      current,
      visited,
    }
  }
}

#[derive(Default)]
struct ReverseGraph<'a> {
  by_return_type: HashMap<&'a str, Vec<&'a str>>,
  containing_abstractions: HashMap<&'a str, Vec<&'a str>>,
}

struct SearchContext<'a, 'r> {
  schema: &'a Schema,
  implementers: &'a HashMap<Name, Implementers>,
  request: &'r Request<'a>,
  distances: &'r HashMap<&'a str, usize>,
  budget: &'r mut Budget,
}

pub(super) fn find_paths<'a>(
  schema: &'a Schema,
  implementers: &'a ImplementerIndex,
  from: &str,
  to: &str,
  options: Map,
) -> ScriptResult<Array> {
  let request = request::parse(schema, from, to, options)?;
  if request.target_avoided() {
    return Ok(Vec::new());
  }
  match &request.target {
    Target::Type(owner) if *owner == request.from => {
      return finish_routes(schema, implementers, request.from, vec![Vec::new()]);
    }
    Target::Field { owner, field } if *owner == request.from => {
      return finish_routes(schema, implementers, request.from, vec![vec![Step::Field(field)]]);
    }
    _ => (),
  }
  let map = implementers.get_or_init(|| schema.implementers_map());
  let mut budget = Budget::default();
  let Some(graph) = build_reverse_graph(schema, &request, map, &mut budget) else {
    return Err(budget_error());
  };
  let distances = reverse_distances(schema, &request, map, &graph);
  let routes = search(schema, map, &request, &distances, &mut budget);
  if routes.len() < request.limit && budget.exhausted {
    return Err(budget_error());
  }
  finish_routes(schema, implementers, request.from, routes)
}

fn budget_error() -> Box<rhai::EvalAltResult> {
  "find_paths: search budget exceeded; narrow max_depth, avoid_fields, or the endpoints".into()
}

fn build_reverse_graph<'a>(
  schema: &'a Schema,
  request: &Request<'a>,
  implementers: &'a HashMap<Name, Implementers>,
  budget: &mut Budget,
) -> Option<ReverseGraph<'a>> {
  let owner = request.target.owner();
  let final_field = request.target.final_field();
  let introspective = request.from.starts_with("__") || owner.starts_with("__");
  let mut graph = ReverseGraph::default();
  for (name, ty) in &schema.types {
    let name = name.as_str();
    if !introspective && name.starts_with("__") {
      continue;
    }
    for (field_name, field) in fields(ty).into_iter().flatten() {
      budget.scan().then_some(())?;
      let field_name = field_name.as_str();
      if request.is_avoided(name, field_name) || final_field.is_some_and(|field| name == owner && field_name == field) {
        continue;
      }
      graph
        .by_return_type
        .entry(field.ty.inner_named_type().as_str())
        .or_default()
        .push(name);
    }
    match ty {
      ExtendedType::Union(union) => {
        for member in &union.members {
          budget.scan().then_some(())?;
          graph
            .containing_abstractions
            .entry(member.as_str())
            .or_default()
            .push(name);
        }
      }
      ExtendedType::Interface(_) => {
        for object in implementers.get(name).into_iter().flat_map(|index| &index.objects) {
          budget.scan().then_some(())?;
          graph
            .containing_abstractions
            .entry(object.as_str())
            .or_default()
            .push(name);
        }
      }
      _ => (),
    }
  }
  Some(graph)
}

fn reverse_distances<'a>(
  schema: &'a Schema,
  request: &Request<'a>,
  implementers: &'a HashMap<Name, Implementers>,
  graph: &ReverseGraph<'a>,
) -> HashMap<&'a str, usize> {
  let owner = request.target.owner();
  let max = request.prefix_depth();
  let mut distances: HashMap<&'a str, usize> = HashMap::default();
  let mut pending = VecDeque::new();
  if distances.insert(owner, 0).is_none() {
    pending.push_back((owner, 0));
  }
  match &schema.types[owner] {
    ExtendedType::Union(union) => {
      for member in &union.members {
        let node = member.as_str();
        if distances.insert(node, 0).is_none() {
          pending.push_back((node, 0));
        }
      }
    }
    ExtendedType::Interface(_) => {
      for object in implementers.get(owner).into_iter().flat_map(|index| &index.objects) {
        let node = object.as_str();
        if distances.insert(node, 0).is_none() {
          pending.push_back((node, 0));
        }
      }
    }
    _ => (),
  }
  while let Some((node, distance)) = pending.pop_front() {
    if distances.get(node).copied() != Some(distance) {
      continue;
    }
    if distance < max {
      for &predecessor in graph.by_return_type.get(node).into_iter().flatten() {
        let next = distance + 1;
        if distances.get(predecessor).is_none_or(|&known| next < known) {
          distances.insert(predecessor, next);
          pending.push_back((predecessor, next));
        }
      }
    }
    for &abstract_name in graph.containing_abstractions.get(node).into_iter().flatten() {
      if distances.get(abstract_name).is_none_or(|&known| distance < known) {
        distances.insert(abstract_name, distance);
        pending.push_front((abstract_name, distance));
      }
    }
  }
  distances
}

impl<'a, 'r> SearchContext<'a, 'r> {
  fn add_member(&mut self, state: &State<'a>, member: &'a str, edges: &mut Vec<(Step<'a>, &'a str)>) -> bool {
    if !self.budget.scan() {
      return false;
    }
    let owner = self.request.target.owner();
    if member == owner || state.visited.contains(&member) {
      return true;
    }
    let Some(rest) = self.distances.get(member).copied() else {
      return true;
    };
    if state.depth + rest > self.request.prefix_depth() {
      return true;
    }
    edges.push((Step::Condition(member), member));
    true
  }

  fn collect_fields(&mut self, state: &State<'a>, edges: &mut Vec<(Step<'a>, &'a str)>) -> bool {
    let prefix = self.request.prefix_depth();
    if state.depth >= prefix {
      return true;
    }
    let schema = self.schema;
    let Some(field_map) = fields(&schema.types[state.current]) else {
      return true;
    };
    for (name, field) in field_map {
      if !self.budget.scan() {
        return false;
      }
      let name = name.as_str();
      if self.request.is_avoided(state.current, name) {
        continue;
      }
      let next = field.ty.inner_named_type().as_str();
      if state.visited.contains(&next) {
        continue;
      }
      let Some(rest) = self.distances.get(next).copied() else {
        continue;
      };
      if state.depth + 1 + rest > prefix {
        continue;
      }
      edges.push((Step::Field(name), next));
    }
    true
  }

  fn collect_conditions(&mut self, state: &State<'a>, edges: &mut Vec<(Step<'a>, &'a str)>) -> bool {
    if matches!(state.steps.last(), Some(Step::Condition(_))) {
      return true;
    }
    let owner = self.request.target.owner();
    if self.distances.get(state.current) == Some(&0) && !state.visited.contains(&owner) {
      edges.push((Step::Condition(owner), owner));
    }
    let schema = self.schema;
    match &schema.types[state.current] {
      ExtendedType::Union(union) => {
        for member in &union.members {
          if !self.add_member(state, member.as_str(), edges) {
            return false;
          }
        }
      }
      ExtendedType::Interface(_) => {
        let implementers = self.implementers;
        for object in implementers
          .get(state.current)
          .into_iter()
          .flat_map(|index| &index.objects)
        {
          if !self.add_member(state, object.as_str(), edges) {
            return false;
          }
        }
      }
      _ => (),
    }
    true
  }

  fn edges(&mut self, state: &State<'a>) -> Option<Vec<(Step<'a>, &'a str)>> {
    let mut edges = Vec::new();
    if !self.collect_fields(state, &mut edges) || !self.collect_conditions(state, &mut edges) {
      return None;
    }
    edges.sort_by_key(|&(step, _)| step);
    Some(edges)
  }
}

fn search<'a>(
  schema: &'a Schema,
  implementers: &'a HashMap<Name, Implementers>,
  request: &Request<'a>,
  distances: &HashMap<&'a str, usize>,
  budget: &mut Budget,
) -> Vec<Vec<Step<'a>>> {
  let owner = request.target.owner();
  let final_field = request.target.final_field();
  let prefix = request.prefix_depth();
  let Some(start_rest) = distances.get(request.from).copied().filter(|&rest| rest <= prefix) else {
    return Vec::new();
  };
  let mut context = SearchContext {
    schema,
    implementers,
    request,
    distances,
    budget,
  };
  let mut heap = BinaryHeap::new();
  if !context.budget.state() {
    return Vec::new();
  }
  heap.push(Reverse(State {
    estimate: start_rest,
    conditions: 0,
    steps: Vec::new(),
    depth: 0,
    current: request.from,
    visited: vec![request.from],
  }));
  let mut routes = Vec::new();
  while let Some(Reverse(state)) = heap.pop() {
    if state.current == owner {
      let mut steps = state.steps;
      if let Some(field) = final_field {
        steps.push(Step::Field(field));
      }
      routes.push(steps);
      if routes.len() >= request.limit {
        break;
      }
      continue;
    }
    let Some(edges) = context.edges(&state) else {
      return routes;
    };
    let (complete, rest): (Vec<_>, Vec<_>) = edges.into_iter().partition(|&(_, next)| next == owner);
    let mut complete_children = 0;
    // Complete children finish in s + 1 total steps; remaining siblings need at
    // least one more step (s + 2), so enough complete children can prune them.
    for (step, next) in complete.into_iter().chain(rest) {
      if !context.budget.state() {
        return routes;
      }
      let rest = context.distances.get(next).copied().unwrap_or(0);
      heap.push(Reverse(state.child(step, next, rest)));
      if next == owner {
        complete_children += 1;
        if routes.len() + complete_children >= request.limit {
          break;
        }
      }
    }
  }
  routes
}

fn finish_routes<'a>(
  schema: &'a Schema,
  implementers: &'a ImplementerIndex,
  from: &'a str,
  routes: Vec<Vec<Step<'a>>>,
) -> ScriptResult<Array> {
  routes
    .into_iter()
    .map(|steps| {
      let steps: Vec<String> = steps
        .into_iter()
        .map(|step| match step {
          Step::Field(name) => name.to_owned(),
          Step::Condition(name) => format!("... on {name}"),
        })
        .collect();
      follow_fields::resolve(schema, implementers, from, &steps, "find_paths").map(Dynamic::from_map)
    })
    .collect()
}
