//! The one path every tool call takes: whose data, limits, timeout,
//! cancellation, metrics and the log line. Tools can't opt out of it.

use std::cell::Cell;
use std::time::Instant;

use axum::http::request::Parts;
use iskworks_core::AccessTokenId;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer};

use super::auth::McpCaller;
use super::limits::{seconds, CALL_TIMEOUT, CONCURRENT_CALLS, HEAVY_PER_MINUTE};
use super::McpServer;
use crate::CURRENT_USER;

const CALLS: &str = "iskworks_mcp_tool_calls_total";
const DURATION: &str = "iskworks_mcp_tool_duration_seconds";
/// The tool label for a name we don't have; the client picks that text.
const UNKNOWN: &str = "unknown";

#[derive(Clone, Copy)]
enum Outcome {
    Ok,
    ToolError,
    Limited,
    Timeout,
    Cancelled,
    Internal,
}

impl Outcome {
    const ALL: [Self; 6] = [
        Self::Ok,
        Self::ToolError,
        Self::Limited,
        Self::Timeout,
        Self::Cancelled,
        Self::Internal,
    ];

    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::ToolError => "tool_error",
            Self::Limited => "limited",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Internal => "internal",
        }
    }
}

/// Registers every series at 0, so an alert sees the first increment.
pub(crate) fn init_metrics(tools: &[&'static str]) {
    for tool in tools {
        for outcome in Outcome::ALL {
            metrics::counter!(CALLS, "tool" => *tool, "outcome" => outcome.as_str()).increment(0);
        }
    }
}

tokio::task_local! {
    /// Set when the running tool failed through our own fault. By the time
    /// the wrapper sees the result it is only an error text.
    static INTERNAL: Cell<bool>;
}

pub(super) fn mark_internal() {
    let _ = INTERNAL.try_with(|internal| internal.set(true));
}

/// Reports the call when dropped, so a panicking tool is counted too.
struct Report {
    tool: &'static str,
    token_id: AccessTokenId,
    started: Instant,
    outcome: Outcome,
    /// The answer's size as text. The structured copy is as big again.
    bytes: usize,
}

impl Drop for Report {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed();
        let outcome = self.outcome.as_str();
        metrics::counter!(CALLS, "tool" => self.tool, "outcome" => outcome).increment(1);
        metrics::histogram!(DURATION, "tool" => self.tool).record(elapsed.as_secs_f64());
        // Never the arguments or the answer: both are the user's data.
        tracing::info!(
            tool = self.tool,
            outcome,
            duration_ms = elapsed.as_millis() as u64,
            bytes = self.bytes,
            token_id = %self.token_id.0,
            "mcp tool call"
        );
    }
}

/// Whether a call prices a whole plan or market scope. Listing the plans
/// doesn't.
fn is_heavy(request: &CallToolRequestParams) -> bool {
    match request.name.as_ref() {
        "find_opportunities" => true,
        "get_build_plan" => request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("build"))
            .is_some_and(|build| !build.is_null()),
        _ => false,
    }
}

fn text_bytes(response: &CallToolResponse) -> usize {
    let CallToolResponse::Complete(result) = response else {
        return 0;
    };
    let texts = result.content.iter().filter_map(ContentBlock::as_text);
    texts.map(|text| text.text.len()).sum()
}

fn failed(message: impl Into<String>) -> Result<CallToolResponse, ErrorData> {
    Ok(CallToolResult::error(vec![ContentBlock::text(message.into())]).into())
}

impl McpServer {
    pub(super) async fn run_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = context
            .extensions
            .get::<Parts>()
            .and_then(|parts| parts.extensions.get::<McpCaller>())
            .cloned()
            .ok_or_else(|| ErrorData::internal_error("No authenticated caller.", None))?;
        let known = self
            .names
            .iter()
            .copied()
            .find(|name| *name == request.name);
        let mut report = Report {
            tool: known.unwrap_or(UNKNOWN),
            token_id: caller.token_id,
            started: Instant::now(),
            outcome: Outcome::Internal,
            bytes: 0,
        };
        if known.is_none() {
            report.outcome = Outcome::ToolError;
            return Err(ErrorData::invalid_params("tool not found", None));
        }

        // rmcp keeps a tool running after the client has gone.
        let gone = context.ct.clone();
        let (outcome, result) = tokio::select! {
            () = gone.cancelled() => (Outcome::Cancelled, failed("The request was cancelled.")),
            done = self.run_limited(caller, request, context) => done,
        };
        report.outcome = outcome;
        report.bytes = result.as_ref().map_or(0, text_bytes);
        result
    }

    async fn run_limited(
        &self,
        caller: McpCaller,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> (Outcome, Result<CallToolResponse, ErrorData>) {
        let Some(_slot) = self.limits.slot(caller.user.user_id).await else {
            return (
                Outcome::Limited,
                failed(format!(
                    "{CONCURRENT_CALLS} calls are already running. Wait for one to finish, \
                     then try again."
                )),
            );
        };
        // After the slot, so a call that never ran costs nothing.
        if is_heavy(&request) {
            if let Err(wait) = self.limits.admit_heavy(caller.user.user_id, Instant::now()) {
                return (
                    Outcome::Limited,
                    failed(format!(
                        "This tool can run {HEAVY_PER_MINUTE} times a minute. Try again in {}s.",
                        seconds(wait)
                    )),
                );
            }
        }
        // rmcp runs handlers in a task of their own, which loses the scope
        // the middleware could have set.
        let call = CURRENT_USER.scope(
            Some(caller.user),
            INTERNAL.scope(Cell::new(false), async {
                let result = self
                    .tools
                    .call(ToolCallContext::new(self, request, context))
                    .await;
                (INTERNAL.with(Cell::get), result)
            }),
        );
        let Ok((internal, result)) = tokio::time::timeout(CALL_TIMEOUT, call).await else {
            return (
                Outcome::Timeout,
                failed(format!(
                    "The call took longer than {}s and was stopped. Ask for less, or try \
                     again later.",
                    CALL_TIMEOUT.as_secs()
                )),
            );
        };
        let outcome = match &result {
            _ if internal => Outcome::Internal,
            Ok(CallToolResponse::Complete(done)) if done.is_error != Some(true) => Outcome::Ok,
            Ok(CallToolResponse::Complete(_)) => Outcome::ToolError,
            _ => Outcome::Internal,
        };
        (outcome, result)
    }
}
