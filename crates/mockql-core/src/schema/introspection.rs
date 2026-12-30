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

//! Schema loading via GraphQL introspection.

use crate::Header;
use cynic::GraphQlResponse;
use cynic::http::CynicReqwestError;
use cynic_introspection::IntrospectionQuery;
use cynic_introspection::SchemaError;
use cynic_introspection::SpecificationVersion;
use reqwest::Client;
use reqwest::StatusCode;
use reqwest::Url;
use reqwest::header::HeaderMap;
use serde_json::Value;

/// Reconstructs SDL using the newest supported introspection query.
pub async fn load_schema_with_introspection(
  url: &Url,
  headers: &[Header],
  client: &Client,
) -> Result<String, IntrospectionError> {
  use SpecificationVersion::{June2018, October2021, September2025};
  let mut version = September2025;
  loop {
    match execute_introspection_query(url, headers, client, version).await {
      Ok(data) => return to_sdl(data),
      Err(IntrospectionError::GraphqlErrors(_)) if version != June2018 => {
        version = if version == September2025 {
          October2021
        } else {
          June2018
        };
      }
      Err(error) => return Err(error),
    }
  }
}

fn to_sdl(mut data: IntrospectionQuery) -> Result<String, IntrospectionError> {
  // Cynic 3.13 discards specifiedByURL in into_schema and expects a quoted SDL literal in its printer.
  let mut urls: std::collections::HashMap<_, _> = data
    .introspected_schema
    .as_mut()
    .ok_or(IntrospectionError::MissingSchema)?
    .types
    .iter_mut()
    .filter_map(|t| {
      t.specified_by_url
        .take()
        .zip(t.name.as_ref())
        .map(|(url, name)| (name.clone(), url))
    })
    .collect();
  let mut schema = data.into_schema()?;
  for ty in &mut schema.types {
    if let cynic_introspection::Type::Scalar(scalar) = ty
      && let Some(url) = urls.remove(&scalar.name)
    {
      scalar.specified_by_url = Some(apollo_compiler::ast::Value::String(url).serialize().to_string());
    }
  }
  Ok(schema.to_sdl())
}

fn query(version: SpecificationVersion) -> cynic::Operation<IntrospectionQuery, ()> {
  let mut operation = IntrospectionQuery::with_capabilities(version.capabilities());
  if version == SpecificationVersion::September2025 {
    // Cynic 3.13 requests deprecated arguments but omits the same flag on input fields.
    operation.query = operation
      .query
      .replace("inputFields {", "inputFields(includeDeprecated: true) {");
  }
  operation
}

async fn execute_introspection_query(
  url: &Url,
  headers: &[Header],
  client: &Client,
  version: SpecificationVersion,
) -> Result<IntrospectionQuery, IntrospectionError> {
  let response = client
    .post(url.clone())
    .headers(headers.iter().cloned().collect::<HeaderMap>())
    .json(&query(version))
    .send()
    .await
    .map_err(IntrospectionError::Request)?;
  let status = response.status();
  let body = response.bytes().await.map_err(IntrospectionError::Request)?;
  // A GraphQL validation error on HTTP 400 still allows an older introspection query.
  let response = decode_response(&body).map_err(|error| {
    if status.is_success() {
      IntrospectionError::Json(error)
    } else {
      IntrospectionError::HttpStatus {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
      }
    }
  })?;

  if let Some(errors) = response.errors {
    return Err(IntrospectionError::GraphqlErrors(format!("{errors:?}")));
  }

  response.data.ok_or(IntrospectionError::MissingSchema)
}

fn decode_response(body: &[u8]) -> serde_json::Result<GraphQlResponse<IntrospectionQuery>> {
  serde_json::from_slice(body).or_else(|error| {
    if !error.is_data() {
      return Err(error);
    }
    // GraphQL.js 16.14 adds a location Cynic 3.13 cannot decode on the built-in @deprecated.
    let mut response: Value = serde_json::from_slice(body)?;
    let Some(locations) = response
      .pointer_mut("/data/__schema/directives")
      .and_then(Value::as_array_mut)
      .and_then(|directives| directives.iter_mut().find(|d| d["name"] == "deprecated"))
      .and_then(|d| d.get_mut("locations")?.as_array_mut())
    else {
      return Err(error);
    };
    if !locations.iter().any(|location| location == "DIRECTIVE_DEFINITION") {
      return Err(error);
    }
    locations.retain(|location| location != "DIRECTIVE_DEFINITION");
    serde_json::from_value(response)
  })
}

#[test]
fn accepts_new_deprecated_location_without_ignoring_unrecognized_custom_locations() {
  let mut response = serde_json::json!({"data":{"__schema":{
    "queryType":{"name":"Query"},"mutationType":null,"subscriptionType":null,"types":[],
    "directives":[{"name":"deprecated","description":null,"args":[],"isRepeatable":false,
      "locations":["FIELD_DEFINITION","DIRECTIVE_DEFINITION"]}]
  }}});
  let data = decode_response(&serde_json::to_vec(&response).unwrap())
    .unwrap()
    .data
    .unwrap();
  let schema = data.introspected_schema.unwrap();
  assert_eq!(schema.directives[0].locations.len(), 1);
  response["data"]["__schema"]["directives"][0]["name"] = Value::from("custom");
  assert!(decode_response(&serde_json::to_vec(&response).unwrap()).is_err());
}

#[test]
fn preserves_scalar_specification_urls_as_graphql_strings() {
  let data: IntrospectionQuery = serde_json::from_value(serde_json::json!({"__schema":{
    "queryType":{"name":"Query"},"mutationType":null,"subscriptionType":null,"directives":[],
    "types":[{"kind":"SCALAR","name":"Example","description":null,"fields":null,"interfaces":null,
      "inputFields":null,"possibleTypes":null,"enumValues":null,"isOneOf":null,"specifiedByURL":"https://example.org/spec"}]
  }})).unwrap();
  let sdl = to_sdl(data).unwrap();
  assert!(
    sdl.contains(r#"scalar Example @specifiedBy(url: "https://example.org/spec")"#),
    "{sdl}"
  );
}

#[test]
fn modern_introspection_includes_deprecated_inputs_and_one_of() {
  let modern = query(SpecificationVersion::September2025).query;
  assert_eq!(modern.matches("args(includeDeprecated: true)").count(), 2);
  assert!(modern.contains("inputFields(includeDeprecated: true)"));
  assert!(modern.contains("isOneOf"));
  for version in [SpecificationVersion::October2021, SpecificationVersion::June2018] {
    let legacy = query(version).query;
    assert!(!legacy.contains("inputFields("));
    assert!(!legacy.contains("args("));
    assert!(!legacy.contains("isOneOf"));
  }
}

/// Errors raised while resolving a schema through GraphQL introspection.
#[derive(Debug, thiserror::Error)]
pub enum IntrospectionError {
  /// The HTTP request failed before a response could be received.
  #[error("introspection request failed: {0}")]
  Request(#[source] reqwest::Error),
  /// The server returned a non-success HTTP status.
  #[error("introspection request returned HTTP status: {status}, body: {body}")]
  HttpStatus {
    /// HTTP status code returned by the introspection endpoint.
    status: StatusCode,
    /// Response body returned alongside the HTTP status.
    body: String,
  },
  /// The server returned JSON that could not be decoded.
  #[error("failed to decode introspection response: {0}")]
  Json(#[source] serde_json::Error),
  /// The introspection payload did not contain `data.__schema`.
  #[error("introspection response did not contain a schema")]
  MissingSchema,
  /// The introspection response contained GraphQL execution errors.
  #[error("introspection response contained GraphQL errors: {0}")]
  GraphqlErrors(String),
  /// The introspection response could not be converted into schema SDL.
  #[error("failed to convert introspection response: {0}")]
  Conversion(String),
  /// Apollo rejected the reconstructed schema document.
  #[error("failed to build Apollo schema: {0}")]
  Schema(String),
}

impl From<CynicReqwestError> for IntrospectionError {
  fn from(error: CynicReqwestError) -> Self {
    match error {
      CynicReqwestError::ReqwestError(error) => Self::Request(error),
      CynicReqwestError::ErrorResponse(status, body) => Self::HttpStatus { status, body },
    }
  }
}

impl From<SchemaError> for IntrospectionError {
  fn from(error: SchemaError) -> Self {
    match error {
      SchemaError::IntrospectionQueryFailed => Self::MissingSchema,
      _ => Self::Conversion(error.to_string()),
    }
  }
}
