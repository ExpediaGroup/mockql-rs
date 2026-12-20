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

use rhai::{Dynamic, INT, Map};

/// Compact, JSON-ready description of one schema type.
pub(in crate::codemode::registrar) enum TypeSummary {
  Scalar {
    name: String,
  },
  Object {
    name: String,
    total: usize,
    truncated: bool,
    fields: Vec<String>,
    interfaces: Vec<String>,
  },
  Interface {
    name: String,
    total: usize,
    truncated: bool,
    fields: Vec<String>,
    interfaces: Vec<String>,
    possible_types: Vec<String>,
  },
  Union {
    name: String,
    total: usize,
    truncated: bool,
    possible_types: Vec<String>,
  },
  InputObject {
    name: String,
    total: usize,
    truncated: bool,
    input_fields: Vec<String>,
    required_fields: Vec<String>,
    is_one_of: bool,
  },
  Enum {
    name: String,
    total: usize,
    truncated: bool,
    values: Vec<String>,
  },
}

impl TypeSummary {
  pub(in crate::codemode::registrar) fn into_map(self) -> Map {
    let mut map = Map::new();
    match self {
      Self::Scalar { name } => add_header(&mut map, name, "scalar", 0, false),
      Self::Object {
        name,
        total,
        truncated,
        fields,
        interfaces,
      } => {
        add_header(&mut map, name, "object", total, truncated);
        add_list(&mut map, "fields", fields);
        add_list(&mut map, "interfaces", interfaces);
      }
      Self::Interface {
        name,
        total,
        truncated,
        fields,
        interfaces,
        possible_types,
      } => {
        add_header(&mut map, name, "interface", total, truncated);
        add_list(&mut map, "fields", fields);
        add_list(&mut map, "interfaces", interfaces);
        add_list(&mut map, "possible_types", possible_types);
      }
      Self::Union {
        name,
        total,
        truncated,
        possible_types,
      } => {
        add_header(&mut map, name, "union", total, truncated);
        add_list(&mut map, "possible_types", possible_types);
      }
      Self::InputObject {
        name,
        total,
        truncated,
        input_fields,
        required_fields,
        is_one_of,
      } => {
        add_header(&mut map, name, "input_object", total, truncated);
        add_list(&mut map, "input_fields", input_fields);
        add_list(&mut map, "required_fields", required_fields);
        map.insert("is_one_of".into(), is_one_of.into());
      }
      Self::Enum {
        name,
        total,
        truncated,
        values,
      } => {
        add_header(&mut map, name, "enum", total, truncated);
        add_list(&mut map, "values", values);
      }
    }
    map
  }
}

fn add_header(map: &mut Map, name: String, kind: &'static str, total: usize, truncated: bool) {
  map.insert("name".into(), name.into());
  map.insert("kind".into(), kind.to_string().into());
  map.insert("total".into(), (total as INT).into());
  map.insert("truncated".into(), truncated.into());
}

fn add_list(map: &mut Map, key: &str, items: Vec<String>) {
  map.insert(key.into(), Dynamic::from_iter(items));
}
