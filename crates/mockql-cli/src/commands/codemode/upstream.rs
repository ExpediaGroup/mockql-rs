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

//! Bridge the blocking Rhai worker to the endpoint used for introspection.

use crate::commands::shared::Endpoint;
use mockql_core::codemode::Executor;
use mockql_core::execute_graphql;
use tokio::runtime::Handle;
use tokio::time::timeout_at;

pub(super) fn executor(endpoint: Endpoint) -> Executor {
  let runtime = Handle::current();
  Box::new(move |request, deadline| {
    let response = execute_graphql(
      &endpoint.client,
      endpoint.url.clone(),
      &endpoint.headers,
      &request.query,
      request.operation_name.as_deref(),
      &request.variables,
    );
    runtime.block_on(async {
      timeout_at(deadline.into(), response)
        .await
        .map_err(|_| "Script deadline exceeded")?
        .map_err(|err| err.to_string())
    })
  })
}

#[tokio::test]
async fn script_deadline_interrupts_an_unresponsive_endpoint() {
  use std::time::{Duration, Instant};

  // The socket accepts a connection but never sends an HTTP response.
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let send = executor(Endpoint {
    client: reqwest::Client::builder()
      .no_proxy()
      .timeout(Duration::from_secs(2))
      .build()
      .unwrap(),
    url: format!("http://{}/graphql", listener.local_addr().unwrap())
      .parse()
      .unwrap(),
    headers: Vec::new(),
  });
  let error = tokio::task::spawn_blocking(move || {
    let request = mockql_core::GraphQLSingleRequest {
      query: "{hello}".into(),
      ..Default::default()
    };
    send(request, Instant::now() + Duration::from_millis(50)).unwrap_err()
  })
  .await
  .unwrap();
  assert_eq!(error, "Script deadline exceeded");
}
