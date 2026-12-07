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
use mockql_core::Header;
use mockql_core::MOCK_RESPONSE_EXTENSION_KEY;
use mockql_core::MockServiceRequest;
use mockql_core::SCHEMA_EXTENSION_KEY;
use mockql_core::ServiceError;
use serde::Deserialize;
use serde::de::MapAccess;
use serde::de::SeqAccess;
use serde::de::Visitor;
use serde::de::value::MapAccessDeserializer;
use serde::de::value::SeqAccessDeserializer;
use serde_json_bytes::json;
use std::fmt;
use std::sync::Arc;
use tokio::task::JoinSet;

#[derive(Debug)]
pub(crate) enum GraphQLBatchRequest {
  Single(GraphQLRequest),
  Batch(Vec<GraphQLRequest>),
}

// Dispatch by JSON shape rather than #[serde(untagged)] to preserve serde field errors
// and prevent JSON arrays from deserializing as positional GraphQLRequest structs.
impl<'de> Deserialize<'de> for GraphQLBatchRequest {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    struct BatchVisitor;

    impl<'de> Visitor<'de> for BatchVisitor {
      type Value = GraphQLBatchRequest;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a GraphQL request object or an array of GraphQL request objects")
      }

      fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        GraphQLRequest::deserialize(MapAccessDeserializer::new(map)).map(GraphQLBatchRequest::Single)
      }

      fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Vec::deserialize(SeqAccessDeserializer::new(seq)).map(GraphQLBatchRequest::Batch)
      }
    }

    deserializer.deserialize_any(BatchVisitor)
  }
}

/// Handles single and batched GraphQL requests.
/// Single-request failures return 500; batches always return 200 with per-item error entries.
pub(crate) async fn handle(
  Extension(config): Extension<SharedProxyConfig>,
  State(state): State<SharedProxyState>,
  headers: HeaderMap,
  Json(payload): Json<GraphQLBatchRequest>,
) -> Response {
  let upstream_headers = extract_upstream_headers(headers);

  match payload {
    GraphQLBatchRequest::Single(request) => match execute_single(&config, &state, upstream_headers, request).await {
      Ok(response) => Json(response).into_response(),
      Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, Json(error_response(err.to_string()))).into_response(),
    },
    GraphQLBatchRequest::Batch(requests) => {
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
  request: GraphQLRequest,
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

#[cfg(test)]
mod tests {
  use super::*;
  use axum::Router;
  use axum::routing::post;
  use mockql_core::CliProvider;
  use mockql_core::CodexCliProvider;
  use mockql_core::MockService;
  use mockql_core::ProviderConfig;
  use mockql_core::SerializationFormat;
  use mockql_core::to_schema_with_mock_directive;
  use reqwest::Client;
  use reqwest::Url;
  use serde_json::json;
  use std::time::Duration;
  use tokio::net::TcpListener;
  use tokio::sync::Barrier;

  async fn spawn_router(router: Router) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
      let _ = axum::serve(listener, router).await;
    });
    Url::parse(&format!("http://{addr}/graphql")).unwrap()
  }

  async fn spawn_proxy(upstream_url: Url) -> Url {
    let schema = Arc::new(to_schema_with_mock_directive("type Query { first: String second: String }").unwrap());
    let client = Client::builder().timeout(Duration::from_secs(5)).build().unwrap();
    let state = ProxyState::new_shared(MockService::new(schema, SerializationFormat::Json, client));
    let provider = ProviderConfig::Cli {
      provider: CliProvider::Codex(CodexCliProvider { model: "unused".into() }),
      timeout: Duration::from_secs(5),
    };
    let config = ProxyConfig::new_shared(upstream_url, provider);
    let router = Router::new()
      .route("/graphql", post(handle))
      .with_state(state)
      .layer(Extension(config));
    spawn_router(router).await
  }

  #[tokio::test]
  async fn single_request_executes_and_reports_errors() {
    let upstream_url = spawn_router(Router::new().route(
      "/graphql",
      post(|Json(req): Json<GraphQLRequest>| async move { Json(json!({ "data": { "first": req.query } })) }),
    ))
    .await;
    let proxy_url = spawn_proxy(upstream_url).await;
    let client = Client::new();

    let ok_res = client
      .post(proxy_url.clone())
      .json(&json!({ "query": "{ first }" }))
      .send()
      .await
      .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    let body: serde_json::Value = ok_res.json().await.unwrap();
    assert_eq!(body, json!({ "data": { "first": "{ first }" } }));

    let err_res = client
      .post(proxy_url)
      .json(&json!({ "query": "invalid graphql" }))
      .send()
      .await
      .unwrap();
    assert_eq!(err_res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let err_body: serde_json::Value = err_res.json().await.unwrap();
    assert!(err_body["errors"][0]["message"].is_string());
  }

  #[tokio::test]
  async fn batch_executes_concurrently_and_preserves_order() {
    let barrier = Arc::new(Barrier::new(2));
    let upstream_url = spawn_router(Router::new().route(
      "/graphql",
      post({
        let barrier = Arc::clone(&barrier);
        move |Json(req): Json<GraphQLRequest>| {
          let barrier = Arc::clone(&barrier);
          async move {
            // Barrier requires both requests to be in flight simultaneously.
            barrier.wait().await;
            if req.query.contains("first") {
              tokio::time::sleep(Duration::from_millis(30)).await;
              Json(json!({ "data": { "first": "one" } }))
            } else {
              Json(json!({ "data": { "second": "two" } }))
            }
          }
        }
      }),
    ))
    .await;
    let proxy_url = spawn_proxy(upstream_url).await;

    let res = tokio::time::timeout(
      Duration::from_secs(2),
      Client::new()
        .post(proxy_url)
        .json(&json!([
          { "query": "{ first }" },
          { "query": "{ second }" }
        ]))
        .send(),
    )
    .await
    .expect("batch should not deadlock on barrier")
    .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(
      body,
      json!([
        { "data": { "first": "one" } },
        { "data": { "second": "two" } }
      ])
    );
  }

  #[tokio::test]
  async fn batch_isolates_per_operation_errors_and_handles_empty_batch() {
    let upstream_url = spawn_router(Router::new().route(
      "/graphql",
      post(|| async { Json(json!({ "data": { "first": "ok" } })) }),
    ))
    .await;
    let proxy_url = spawn_proxy(upstream_url).await;
    let client = Client::new();

    let res = client
      .post(proxy_url.clone())
      .json(&json!([
        { "query": "{ first }" },
        { "query": "invalid graphql" },
        { "query": "{ __schema { queryType { name } } }" }
      ]))
      .send()
      .await
      .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = res.json().await.unwrap();
    let items = body.as_array().expect("batch response should be an array");
    assert_eq!(items.len(), 3);
    assert_eq!(items[0], json!({ "data": { "first": "ok" } }));
    assert!(items[1]["errors"][0]["message"].is_string());
    assert_eq!(
      items[2],
      json!({ "data": { "__schema": { "queryType": { "name": "Query" } } } })
    );

    let empty_res = client.post(proxy_url.clone()).json(&json!([])).send().await.unwrap();
    assert_eq!(empty_res.status(), StatusCode::OK);
    assert_eq!(empty_res.json::<serde_json::Value>().await.unwrap(), json!([]));

    let single_item_batch = client
      .post(proxy_url.clone())
      .json(&json!([{ "query": "{ first }" }]))
      .send()
      .await
      .unwrap();
    assert_eq!(single_item_batch.status(), StatusCode::OK);
    assert_eq!(
      single_item_batch.json::<serde_json::Value>().await.unwrap(),
      json!([{ "data": { "first": "ok" } }])
    );

    let missing_query = client.post(proxy_url.clone()).json(&json!({})).send().await.unwrap();
    assert_eq!(missing_query.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(missing_query.text().await.unwrap().contains("missing field `query`"));

    for bad_body in [json!("foo"), json!([1]), json!(["{ first }", null])] {
      let res = client.post(proxy_url.clone()).json(&bad_body).send().await.unwrap();
      assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
  }
}
