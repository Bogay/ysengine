//! The protocol: MCP on stdin and stdout, for clients that start their servers themselves. The SDK
//! speaks both the 2026-07-28 revision and the older ones with a handshake.

use crate::skills::Skills;
use crate::{Answer, Caller, Player};
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, GetSkillRequestParams, GetSkillResult, Implementation, JsonObject, ListResourcesResult, ListSkillsResult,
    ListToolsResult, PaginatedRequestParams, ProgressNotificationParam, ReadResourceRequestParams, ReadResourceResponse, Resource, ServerCapabilities, ServerConfig, SubscriptionFilter, ToolAnnotations,
};
use rmcp::service::{NotificationContext, RequestContext, SubscriptionContext};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use tokio::sync::{oneshot, watch};

/// A call on its way to the player's thread, which takes them in the order they came.
struct Job {
    name: String,
    args: Map<String, Value>,
    client: Client,
    done: oneshot::Sender<Result<Answer, String>>,
}

/// The client's side of a call.
struct Client {
    cancelled: Box<dyn Fn() -> bool + Send>,
    /// How far the call is, for a client that asked to hear of it.
    progress: watch::Sender<(usize, usize)>,
}

impl Caller for Client {
    fn cancelled(&self) -> bool {
        (self.cancelled)()
    }
    fn at(&self, done: usize, all: usize) {
        self.progress.send_replace((done, all));
    }
}

struct Server {
    jobs: Sender<Job>,
    instructions: String,
    /// The tools as they are now. A changed config of the game changes them.
    tools: watch::Receiver<Vec<rmcp::model::Tool>>,
    /// The client began with a handshake: it hears of changed tools without asking to.
    greeted: AtomicBool,
    skills_in: Option<PathBuf>,
}

/// Serve until the client closes stdin.
pub fn serve(mut player: Box<dyn Player>) -> std::io::Result<()> {
    let skills_in = player.skills_in().map(Into::into);
    let instructions = instructions(&*player, &skills_in.as_deref().map(Skills::load).unwrap_or_default());
    player.tools_changed();
    let (list, tools) = watch::channel(listed(&*player));
    let (jobs, todo) = channel::<Job>();
    // Its work blocks, so it has a thread of its own.
    let worker = std::thread::spawn(move || {
        for j in todo {
            if !j.client.cancelled() {
                let mut r = player.call(&j.name, &j.args, &j.client);
                if let Some(new) = player.tools_changed() {
                    let _ = list.send(listed(&*player));
                    // In the reply too: not every client takes in a new list.
                    if let Ok(a) = &mut r {
                        let mut notes = a.data["notes"].as_array().cloned().unwrap_or_default();
                        notes.extend(new.into_iter().map(Value::from));
                        a.data["notes"] = notes.into();
                    }
                }
                let _ = j.done.send(r);
            }
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let served = rt.block_on(async {
        let server = Server { jobs, instructions, tools, greeted: AtomicBool::new(false), skills_in };
        let running = server.serve((tokio::io::stdin(), tokio::io::stdout())).await.map_err(std::io::Error::other)?;
        running.waiting().await.map_err(std::io::Error::other)
    });
    // A read of stdin can be left waiting in the runtime.
    rt.shutdown_background();
    let _ = worker.join();
    served.map(|_| ())
}

/// What the client tells its model about this server.
fn instructions(player: &dyn Player, skills: &Skills) -> String {
    let mut s = player.instructions();
    for k in &skills.all {
        s += &format!("\nSkill {} ({}): {}", k.name(), k.uri, k.frontmatter.description);
    }
    for p in &skills.problems {
        s += &format!("\n{p}");
    }
    s
}

/// The tools as the protocol lists them.
fn listed(player: &dyn Player) -> Vec<rmcp::model::Tool> {
    let tool = |t: &crate::tools::Tool| {
        rmcp::model::Tool::new(t.name.clone(), t.about.clone(), schema(&t.takes))
            .with_raw_output_schema(schema(&t.gives))
            .with_annotations(ToolAnnotations::new().read_only(t.looks).destructive(false).open_world(false))
    };
    player.tools().into_iter().map(tool).collect()
}

fn schema(v: &Value) -> Arc<JsonObject> {
    Arc::new(v.as_object().cloned().unwrap_or_default())
}

impl Server {
    /// Read from disk each time, so an edited skill is served as it is now.
    fn skills(&self) -> Skills {
        self.skills_in.as_deref().map(Skills::load).unwrap_or_default()
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let able = ServerCapabilities::builder().enable_tools().enable_tool_list_changed();
        ServerConfig::new(if self.skills_in.is_some() { able.enable_resources().enable_skills().build() } else { able.build() })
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
        let (progress, mut far) = watch::channel((0, 0));
        let ct = cx.ct.clone();
        let job = Job { name: call.name.to_string(), args: call.arguments.unwrap_or_default(), client: Client { cancelled: Box::new(move || ct.is_cancelled()), progress }, done };
        let mut tools = self.tools.clone();
        tools.mark_unchanged();
        let gone = || ErrorData::internal_error("the session is closed", None);
        self.jobs.send(job).map_err(|_| gone())?;
        if let Some(token) = cx.meta.get_progress_token() {
            // Until the call is done, which drops the sender.
            while far.changed().await.is_ok() {
                let (at, all) = *far.borrow_and_update();
                let _ = cx.peer.notify_progress(ProgressNotificationParam::new(token.clone(), at as f64).with_total(all as f64)).await;
            }
        }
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
    json!({"mcpServers": {"game": {"command": "gay", "args": ["mcp", dir]}, "editor": {"command": "gay", "args": ["mcp", "--edit", dir]}}})
}
