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

//! Core GraphQL request and response types.

use super::minify::MinifyExt;
use super::response_merger::MergeableResponse;
use apollo_compiler::ast::NamedType;
use apollo_compiler::collections::IndexMap;
use apollo_compiler::schema::ExtendedType;
use serde::Deserialize;
use serde::Serialize;
use serde::de::MapAccess;
use serde::de::SeqAccess;
use serde::de::Visitor;
use serde::de::value::MapAccessDeserializer;
use serde::de::value::SeqAccessDeserializer;
use serde_json_bytes::ByteString;
use serde_json_bytes::Map;
use serde_json_bytes::Value;
use std::fmt;
use std::fmt::Display;

/// A single GraphQL JSON request.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GraphQLSingleRequest {
  /// The GraphQL query string.
  pub query: String,
  /// The operation name to execute.
  pub operation_name: Option<String>,
  /// Optional variables for the operation.
  #[serde(default, deserialize_with = "deserialize_null_to_default")]
  pub variables: Map<ByteString, Value>,
  /// Optional extensions.
  #[serde(default, deserialize_with = "deserialize_null_to_default")]
  pub extensions: Map<ByteString, Value>,
}

/// A GraphQL JSON request, either a single operation or a batch of operations.
#[derive(Debug, Clone)]
pub enum GraphQLRequest {
  /// A single GraphQL operation.
  Single(GraphQLSingleRequest),
  /// A batch of GraphQL operations.
  Batch(Vec<GraphQLSingleRequest>),
}

// Dispatch by JSON shape rather than #[serde(untagged)] to preserve serde field errors
// and prevent top-level JSON arrays from deserializing as positional GraphQLSingleRequest structs.
impl<'de> Deserialize<'de> for GraphQLRequest {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    struct RequestVisitor;

    impl<'de> Visitor<'de> for RequestVisitor {
      type Value = GraphQLRequest;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a GraphQL request object or an array of GraphQL request objects")
      }

      fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        GraphQLSingleRequest::deserialize(MapAccessDeserializer::new(map)).map(GraphQLRequest::Single)
      }

      fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Vec::deserialize(SeqAccessDeserializer::new(seq)).map(GraphQLRequest::Batch)
      }
    }

    deserializer.deserialize_any(RequestVisitor)
  }
}

/// The set of filtered types required to describe an operation.
#[derive(Debug)]
pub struct SchemaTypes(pub(crate) IndexMap<NamedType, ExtendedType>);

impl SchemaTypes {
  /// Create a new SchemaTypes
  pub fn new(types: IndexMap<NamedType, ExtendedType>) -> Self {
    Self(types)
  }
}

impl MinifyExt for SchemaTypes {
  fn minify(&self) -> String {
    self
      .0
      .iter()
      .map(|(_, type_)| format!("{}: {}", type_.name().as_str(), type_.minify()))
      .collect::<Vec<String>>()
      .join("\n")
  }
}

impl Display for SchemaTypes {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (_named_type, extended_type) in &self.0 {
      Display::fmt(&extended_type.serialize(), f)?;
    }
    Ok(())
  }
}

/// This is needed because GraphQL clients commonly send `"variables": null`
/// or `"extensions": null`, which would otherwise fail to deserialize
fn deserialize_null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
  D: serde::Deserializer<'de>,
  T: Default + Deserialize<'de>,
{
  <Option<T>>::deserialize(deserializer).map(|x| x.unwrap_or_default())
}

/// A standard GraphQL JSON response.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GraphQLResponse {
  /// The GraphQL `data` payload, if present.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub data: Option<Value>,
  /// The GraphQL `errors` array.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub errors: Vec<Value>,
  /// The GraphQL `extensions` object.
  #[serde(default, skip_serializing_if = "Map::is_empty")]
  pub extensions: Map<ByteString, Value>,
}

impl TryFrom<serde_json::Value> for GraphQLResponse {
  type Error = serde_json::Error;

  fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
    serde_json::from_value(value)
  }
}

impl TryFrom<&str> for GraphQLResponse {
  type Error = serde_json::Error;

  fn try_from(value: &str) -> Result<Self, Self::Error> {
    serde_json::from_str(value)
  }
}

impl MergeableResponse for GraphQLResponse {
  fn data_mut(&mut self) -> &mut Option<Value> {
    &mut self.data
  }

  fn extensions_mut(&mut self) -> &mut Map<ByteString, Value> {
    &mut self.extensions
  }

  fn take_errors_from(&mut self, source: &mut Self) {
    self.errors.append(&mut source.errors);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn deserializes_single_request() {
    let request: GraphQLRequest = serde_json::from_str(
      r#"{"query": "{ hello }", "operationName": "Hello", "variables": null, "extensions": null}"#,
    )
    .expect("single request should deserialize");

    let GraphQLRequest::Single(single) = request else {
      panic!("expected single request variant");
    };
    assert_eq!(single.query, "{ hello }");
    assert_eq!(single.operation_name.as_deref(), Some("Hello"));
    assert!(single.variables.is_empty());
    assert!(single.extensions.is_empty());
  }

  #[test]
  fn deserializes_batch_request() {
    let request: GraphQLRequest =
      serde_json::from_str(r#"[{"query": "{ first }"}, {"query": "{ second }"}]"#).expect("batch should deserialize");

    let GraphQLRequest::Batch(items) = request else {
      panic!("expected batch request variant");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].query, "{ first }");
    assert_eq!(items[1].query, "{ second }");

    let single_item: GraphQLRequest =
      serde_json::from_str(r#"[{"query": "{ only }"}]"#).expect("single-item batch should deserialize");
    assert!(matches!(single_item, GraphQLRequest::Batch(items) if items.len() == 1));

    let empty: GraphQLRequest = serde_json::from_str("[]").expect("empty batch should deserialize");
    assert!(matches!(empty, GraphQLRequest::Batch(items) if items.is_empty()));
  }

  #[test]
  fn rejects_invalid_requests() {
    let err = serde_json::from_str::<GraphQLRequest>("{}").unwrap_err();
    assert!(err.to_string().contains("missing field `query`"));

    for input in [r#""foo""#, "[1]", r#"["{ first }", null]"#] {
      assert!(serde_json::from_str::<GraphQLRequest>(input).is_err());
    }
  }
}
