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

use crate::commands::proxy::config::ProxyConfig;
use crate::commands::proxy::config::SharedProxyConfig;
use crate::commands::proxy::state::ProxyState;
use crate::commands::proxy::state::SharedProxyState;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::ACCEPT_ENCODING;
use axum::http::header::CONTENT_LENGTH;
use axum::http::header::HOST;
use axum::http::header::HeaderMap;
use axum::http::header::HeaderName;
use axum::response::IntoResponse;
use axum::response::Response;
use mockql_core::GraphQLRequest;
use mockql_core::GraphQLResponse;
use mockql_core::GraphQLSingleRequest;
use mockql_core::Header;
use mockql_core::MOCK_RESPONSE_EXTENSION_KEY;
use mockql_core::MockServiceRequest;
use mockql_core::SCHEMA_EXTENSION_KEY;
use mockql_core::ServiceError;
use serde_json_bytes::json;
use std::sync::Arc;
use tokio::task::JoinSet;

/// Handles single and batched GraphQL requests.
/// Single-request failures return 500; batches always return 200 with per-item error entries.
pub(crate) async fn handle(
  Extension(config): Extension<SharedProxyConfig>,
  State(state): State<SharedProxyState>,
  headers: HeaderMap,
  Json(payload): Json<GraphQLRequest>,
) -> Response {
  let upstream_headers = extract_upstream_headers(headers);

  match payload {
    GraphQLRequest::Single(request) => match execute_single(&config, &state, upstream_headers, request).await {
      Ok(response) => Json(response).into_response(),
      Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response(err.to_string()))).into_response(),
    },
    GraphQLRequest::Batch(requests) => {
      // shortcut: unbounded concurrency per batch; add a semaphore if large batches need throttling
      let count = requests.len();
      let mut set = JoinSet::new();
      for (index, request) in requests.into_iter().enumerate() {
        let config = Arc::clone(&config);
        let state = Arc::clone(&state);
        let upstream_headers = upstream_headers.clone();
        set.spawn(async move {
          let response = execute_single(&config, &state, upstream_headers, request)
            .await
            .unwrap_or_else(|err| error_response(err.to_string()));
          (index, response)
        });
      }

      let mut responses = vec![None; count];
      while let Some(joined) = set.join_next().await {
        if let Ok((index, response)) = joined {
          responses[index] = Some(response);
        }
      }

      let responses: Vec<GraphQLResponse> = responses
        .into_iter()
        .map(|response| response.unwrap_or_else(|| error_response("internal error")))
        .collect();

      Json(responses).into_response()
    }
  }
}

async fn execute_single(
  config: &ProxyConfig,
  state: &ProxyState,
  upstream_headers: Vec<Header>,
  request: GraphQLSingleRequest,
) -> Result<GraphQLResponse, ServiceError> {
  let schema_extension = request
    .extensions
    .get(MOCK_RESPONSE_EXTENSION_KEY)
    .and_then(|v| v.get(SCHEMA_EXTENSION_KEY))
    .cloned();

  state
    .mock_service
    .execute(
      MockServiceRequest::builder()
        .operation(request.query)
        .and_operation_name(request.operation_name)
        .variables(request.variables)
        .and_schema_extension(schema_extension)
        .graphql_url(config.graphql_url.clone())
        .graphql_headers(upstream_headers)
        .provider(config.provider.clone())
        .build(),
    )
    .await
}

fn error_response(message: impl Into<String>) -> GraphQLResponse {
  GraphQLResponse {
    errors: vec![json!({ "message": message.into() })],
    ..Default::default()
  }
}

/// Extracts headers suitable for forwarding to the upstream GraphQL endpoint.
/// Filters out following headers:
/// - `Host` (must match the upstream, not the proxy)
/// - `Content-Length` (body size changes after re-serialization)
/// - `Accept-Encoding` (`reqwest` will handle content decoding).
fn extract_upstream_headers(headers: HeaderMap) -> Vec<Header> {
  const FILTERED: [HeaderName; 3] = [HOST, CONTENT_LENGTH, ACCEPT_ENCODING];
  headers
    .into_iter()
    .filter_map(|(name, value)| Some((name?, value)))
    .filter(|(name, _)| !FILTERED.contains(name))
    .collect()
}
