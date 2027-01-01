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

//! Stateless Streamable HTTP MCP transport on 127.0.0.1.

use super::super::server::Server;
use crate::CliError;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

pub(in super::super) async fn serve(server: Server, port: u16) -> Result<(), CliError> {
  let config = StreamableHttpServerConfig::default().with_legacy_session_mode(false);
  let cancel = config.cancellation_token.clone();
  let service = StreamableHttpService::new(
    move || Ok(server.clone()),
    Arc::new(NeverSessionManager::default()),
    config,
  );
  let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
    .await
    .map_err(|err| CliError::Message(format!("failed to bind 127.0.0.1:{port}: {err}")))?;
  let addr = listener
    .local_addr()
    .map_err(|err| CliError::Message(format!("HTTP server failed: {err}")))?;
  let shutdown = shutdown_signal()?;
  eprintln!("http://{addr}/mcp");
  let serve = axum::serve(listener, axum::Router::new().route_service("/mcp", service))
    .with_graceful_shutdown(cancel.clone().cancelled_owned());
  // Bound the drain wait so a stalled HTTP client cannot keep the process alive after a signal.
  tokio::select! {
    result = serve => result.map_err(|err| CliError::Message(format!("HTTP server failed: {err}")))?,
    () = async {
      shutdown.await;
      cancel.cancel();
      tokio::time::sleep(SHUTDOWN_DRAIN_TIMEOUT).await;
    } => {}
  }
  Ok(())
}

#[cfg(unix)]
fn shutdown_signal() -> Result<impl Future<Output = ()>, CliError> {
  use tokio::signal::unix::{SignalKind, signal};
  let mut sigint = signal(SignalKind::interrupt())
    .map_err(|err| CliError::Message(format!("failed to install SIGINT handler: {err}")))?;
  let mut sigterm = signal(SignalKind::terminate())
    .map_err(|err| CliError::Message(format!("failed to install SIGTERM handler: {err}")))?;
  Ok(async move {
    tokio::select! {
      _ = sigint.recv() => {}
      _ = sigterm.recv() => {}
    }
  })
}

#[cfg(windows)]
fn shutdown_signal() -> Result<impl Future<Output = ()>, CliError> {
  let mut ctrl_c = tokio::signal::windows::ctrl_c()
    .map_err(|err| CliError::Message(format!("failed to install Ctrl+C handler: {err}")))?;
  Ok(async move {
    let _ = ctrl_c.recv().await;
  })
}
