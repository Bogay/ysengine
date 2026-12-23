//! The protocol: MCP on stdin and stdout, for clients that start their servers themselves. The SDK
//! speaks both the 2026-07-28 revision and the older ones with a handshake.

use crate::session::{Answer, Session};
use crate::skills::Skills;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetSkillRequestParams, GetSkillResult, Implementation, JsonObject, ListResourcesResult, ListSkillsResult,
    ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, Resource, ServerCapabilities, ServerConfig, SubscriptionFilter, ToolAnnotations,
};
use rmcp::service::{NotificationContext, RequestContext, SubscriptionContext};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use tokio::sync::{oneshot, watch};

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
    /// The tools as they are now. A changed config of the game changes them.
    tools: watch::Receiver<Vec<rmcp::model::Tool>>,
    /// The client began with a handshake: it hears of changed tools without asking to.
    greeted: AtomicBool,
    dir: PathBuf,
}

/// Serve until the client closes stdin.
pub fn serve(mut session: Session) -> std::io::Result<()> {
    let dir = session.dir().to_path_buf();
    let instructions = instructions(&session, &Skills::load(&dir));
    session.tools_changed();
    let (list, tools) = watch::channel(listed(&session));
    let (jobs, todo) = channel::<Job>();
    // The session's work blocks, so it has a thread of its own.
    let worker = std::thread::spawn(move || {
        for j in todo {
            if !(j.cancelled)() {
                let mut r = session.call(&j.name, &j.args, &*j.cancelled);
                if session.tools_changed() {
                    let _ = list.send(listed(&session));
                    if let Ok(a) = &mut r {
                        say_tools(&mut a.data, &session);
                    }
                }
                let _ = j.done.send(r);
            }
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let served = rt.block_on(async {
        let server = Server { jobs, instructions, tools, greeted: AtomicBool::new(false), dir };
        let running = server.serve((tokio::io::stdin(), tokio::io::stdout())).await.map_err(std::io::Error::other)?;
        running.waiting().await.map_err(std::io::Error::other)
    });
    // A read of stdin can be left waiting in the runtime.
    rt.shutdown_background();
    let _ = worker.join();
    served.map(|_| ())
}

/// What the client tells its model about this server.
fn instructions(session: &Session, skills: &Skills) -> String {
    let (about, game) = (session.about(), session.game());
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
    if !game.guide.is_empty() {
        s += &format!("\nThe game says: {}", game.guide);
    }
    for t in &game.tools {
        s += &format!("\nIts own tool {}: {}", t.tool.name, t.tool.about);
    }
    for k in &skills.all {
        s += &format!("\nSkill {} ({}): {}", k.name(), k.uri, k.frontmatter.description);
    }
    for p in game.problems.iter().chain(&skills.problems) {
        s += &format!("\n{p}");
    }
    s
}

/// Tell the agent about its new tools in a reply too: not every client takes in a new list.
fn say_tools(data: &mut Value, session: &Session) {
    let names: Vec<&str> = session.game().tools.iter().map(|t| t.tool.name.as_str()).collect();
    let mut notes = vec![json!(if names.is_empty() { "The game has no tools of its own now.".to_string() } else { format!("The game's own tools are now {}.", names.join(", ")) })];
    notes.extend(session.game().problems.iter().map(|p| json!(p)));
    match data["notes"].as_array_mut() {
        Some(all) => all.extend(notes),
        None => data["notes"] = json!(notes),
    }
}

/// The session's tools as the protocol lists them.
fn listed(session: &Session) -> Vec<rmcp::model::Tool> {
    let tool = |t: &crate::tools::Tool| {
        rmcp::model::Tool::new(t.name.clone(), t.about.clone(), schema(&t.takes))
            .with_raw_output_schema(schema(&t.gives))
            .with_annotations(ToolAnnotations::new().read_only(t.looks).destructive(false).open_world(false))
    };
    session.tools().map(tool).collect()
}

fn schema(v: &Value) -> Arc<JsonObject> {
    Arc::new(v.as_object().cloned().unwrap_or_default())
}

impl Server {
    /// Read from disk each time, so an edited skill is served as it is now.
    fn skills(&self) -> Skills {
        Skills::load(&self.dir)
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_tool_list_changed().enable_resources().enable_skills().build())
            .with_server_info(Implementation::new("gay", gay_formats::version::VERSION))
            .with_instructions(self.instructions.clone())
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.borrow().clone()))
    }

    async fn on_initialized(&self, _: NotificationContext<RoleServer>) {
        self.greeted.store(true, Ordering::Relaxed);
    }

    fn accepted_subscription_filter(&self, _: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        Some(SubscriptionFilter::builder().tools_list_changed().build())
    }

    async fn listen(&self, cx: SubscriptionContext) -> Result<(), ErrorData> {
        let mut tools = self.tools.clone();
        tools.mark_unchanged();
        loop {
            tokio::select! {
                () = cx.cancelled() => return Ok(()),
                r = tools.changed() => {
                    if r.is_err() || cx.sink().notify_tool_list_changed().await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn list_resources(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListResourcesResult, ErrorData> {
        let all = self.skills().all.into_iter().map(|k| Resource::new(k.uri.clone(), k.name()).with_description(k.frontmatter.description.clone()).with_mime_type("text/markdown"));
        Ok(ListResourcesResult::with_all_items(all.collect()))
    }

    async fn read_resource(&self, asked: ReadResourceRequestParams, _: RequestContext<RoleServer>) -> Result<ReadResourceResponse, ErrorData> {
        self.skills().read(&asked.uri).map(Into::into).ok_or_else(|| ErrorData::resource_not_found(format!("there is no {}", asked.uri), None))
    }

    async fn list_skills(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListSkillsResult, ErrorData> {
        Ok(ListSkillsResult::with_all_items(self.skills().all).with_ttl_ms(0).with_cache_scope(CacheScope::Private))
    }

    async fn get_skill(&self, asked: GetSkillRequestParams, _: RequestContext<RoleServer>) -> Result<GetSkillResult, ErrorData> {
        let skill = self.skills().all.into_iter().find(|k| k.uri == asked.uri).ok_or_else(|| ErrorData::invalid_params(format!("there is no skill {}", asked.uri), None))?;
        Ok(GetSkillResult::new(skill).with_ttl_ms(0).with_cache_scope(CacheScope::Private))
    }

    async fn call_tool(&self, call: CallToolRequestParams, cx: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        let (done, wait) = oneshot::channel();
        let ct = cx.ct.clone();
        let job = Job { name: call.name.to_string(), args: call.arguments.unwrap_or_default(), cancelled: Box::new(move || ct.is_cancelled()), done };
        let mut tools = self.tools.clone();
        tools.mark_unchanged();
        let gone = || ErrorData::internal_error("the session is closed", None);
        self.jobs.send(job).map_err(|_| gone())?;
        let answer = wait.await.map_err(|_| gone())?;
        if self.greeted.load(Ordering::Relaxed) && tools.has_changed().unwrap_or(false) {
            let _ = cx.peer.notify_tool_list_changed().await;
        }
        let result = match answer {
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
