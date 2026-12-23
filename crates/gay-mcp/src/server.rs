//! The protocol: MCP on stdin and stdout, for clients that start their servers themselves. The SDK
//! speaks both the 2026-07-28 revision and the older ones with a handshake.

use crate::session::{Answer, Session};
use crate::tools;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, ToolAnnotations};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use tokio::sync::oneshot;

/// A call on its way to the session's thread, which takes them in the order they came.
struct Job {
    name: String,
    args: Map<String, Value>,
    cancelled: Box<dyn Fn() -> bool + Send>,
    done: oneshot::Sender<Result<Answer, String>>,
}

struct Server {
    jobs: Sender<Job>,
    instructions: String,
    read_only: bool,
}

/// Serve until the client closes stdin.
pub fn serve(mut session: Session, read_only: bool) -> std::io::Result<()> {
    let instructions = instructions(session.about());
    let (jobs, todo) = channel::<Job>();
    // The session's work blocks, so it has a thread of its own.
    let worker = std::thread::spawn(move || {
        for j in todo {
            if !(j.cancelled)() {
                let _ = j.done.send(session.call(&j.name, &j.args, &*j.cancelled));
            }
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let served = rt.block_on(async {
        let server = Server { jobs, instructions, read_only };
        let running = server.serve((tokio::io::stdin(), tokio::io::stdout())).await.map_err(std::io::Error::other)?;
        running.waiting().await.map_err(std::io::Error::other)
    });
    // A read of stdin can be left waiting in the runtime.
    rt.shutdown_background();
    let _ = worker.join();
    served.map(|_| ())
}

/// What the client tells its model about this server.
fn instructions(about: &Value) -> String {
    let mut s = String::from("Plays one GAY Engine game, without a window. The game stands still between calls: `step` runs it and `picture` and `state` show it. Its files can be edited meanwhile, and the next call loads the changes and keeps the state.");
    let text = |k: &str| about[k].as_str();
    if let Some(t) = text("title") {
        let rate = match about["tick-rate"].as_u64() {
            Some(0) => "it is turn-based: one update for each event".to_string(),
            Some(r) => format!("{r} updates are a second"),
            None => String::new(),
        };
        s += &format!("\nThe game: {t}, {} x {} pixels; {rate}.", about["width"], about["height"]);
    }
    let keys: Vec<&str> = about["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !keys.is_empty() {
        s += &format!("\nKeys it reads: {}.", keys.join(", "));
    }
    if let Some(e) = text("error") {
        s += &format!("\nIt does not start yet: {e}");
    }
    s
}

fn schema(v: &Value) -> Arc<JsonObject> {
    Arc::new(v.as_object().cloned().unwrap_or_default())
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("gay", gay_formats::version::VERSION))
            .with_instructions(self.instructions.clone())
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let tools = tools::list(self.read_only).into_iter().map(|t| {
            rmcp::model::Tool::new(t.name, t.about, schema(&t.takes))
                .with_raw_output_schema(schema(&t.gives))
                .with_annotations(ToolAnnotations::new().read_only(t.looks).destructive(false).open_world(false))
        });
        Ok(ListToolsResult::with_all_items(tools.collect()))
    }

    async fn call_tool(&self, call: CallToolRequestParams, cx: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let (done, wait) = oneshot::channel();
        let ct = cx.ct.clone();
        let job = Job { name: call.name.to_string(), args: call.arguments.unwrap_or_default(), cancelled: Box::new(move || ct.is_cancelled()), done };
        let gone = || ErrorData::internal_error("the session is closed", None);
        self.jobs.send(job).map_err(|_| gone())?;
        let result = match wait.await.map_err(|_| gone())? {
            Ok(a) => {
                // As text too, for clients that don't read structured results.
                let mut content = vec![ContentBlock::text(a.data.to_string())];
                content.extend(a.picture.map(|p| ContentBlock::image(p, "image/png")));
                let mut r = CallToolResult::success(content);
                r.structured_content = Some(a.data);
                r
            }
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        };
        Ok(result.into())
    }
}

/// A line of the client's settings that starts this server for `dir`, for `gay mcp --help`.
pub fn example(dir: &str) -> Value {
    json!({"mcpServers": {"game": {"command": "gay", "args": ["mcp", dir]}}})
}
