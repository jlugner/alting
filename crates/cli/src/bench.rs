use alting_core::AltingClient;
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, ChannelKind, ChecklistItem, ChecklistStatus,
    CreateAgentRequest, CreateChannelRequest, CreatePromptRequest, MessageBlock, MessageId,
    MessageView, PrincipalId, PromptOption, PromptStyle, ResolvePromptRequest, SendMessageRequest,
    ToolTraceStep, TraceStatus,
};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const MAX_SEED_CONCURRENCY: usize = 8;

#[derive(Debug, Args)]
pub struct BenchArgs {
    #[command(subcommand)]
    pub command: BenchCommand,
}

#[derive(Debug, Subcommand)]
pub enum BenchCommand {
    /// Populate channels, bots, structured message blocks, threads, pins, and reactions
    Seed {
        /// Number of channels to ensure exist (first 6 are named workspace channels)
        #[arg(long, default_value_t = 6)]
        channels: usize,
        /// Approximate total messages to send across channels and threads
        #[arg(long, default_value_t = 600)]
        messages: usize,
        /// Number of threaded conversations (3-5 replies each) to populate
        #[arg(long, default_value_t = 25)]
        threads: usize,
    },
    /// Send concurrent burst messages and report latency percentiles
    Burst {
        /// Target channel slug or id
        #[arg(long, default_value = "general")]
        channel: String,
        /// Number of messages to send
        #[arg(long, default_value_t = 100)]
        count: usize,
        /// Maximum concurrent in-flight requests
        #[arg(long, default_value_t = 8)]
        concurrency: usize,
    },
}

#[derive(Debug, Serialize)]
struct SeedSummary {
    channels_created: usize,
    messages_sent: usize,
    threads_populated: usize,
    elapsed_ms: u64,
    msgs_per_sec: f64,
}

#[derive(Debug, Serialize)]
struct BurstSummary {
    count: usize,
    elapsed_ms: u64,
    msgs_per_sec: f64,
    p50_ms: f64,
    p95_ms: f64,
    max_ms: f64,
}

#[derive(Debug, Clone)]
struct ChannelSpec {
    name: String,
    kind: ChannelKind,
    topic: &'static str,
    description: &'static str,
}

#[derive(Debug, Clone, Copy)]
enum AuthorRole {
    Human,
    Grok,
    ClawOps,
}

#[derive(Debug, Clone)]
struct PlannedMessage {
    author: AuthorRole,
    body: String,
    blocks: Vec<MessageBlock>,
}

struct BotClients {
    grok: Option<AltingClient>,
    claw_ops: Option<AltingClient>,
    bot_ids: Vec<PrincipalId>,
}

impl BotClients {
    fn client_for<'a>(&'a self, role: AuthorRole, fallback: &'a AltingClient) -> &'a AltingClient {
        match role {
            AuthorRole::Human => fallback,
            AuthorRole::Grok => self.grok.as_ref().unwrap_or(fallback),
            AuthorRole::ClawOps => self.claw_ops.as_ref().unwrap_or(fallback),
        }
    }
}

pub async fn run_bench_command(
    client: AltingClient,
    args: BenchArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    match args.command {
        BenchCommand::Seed {
            channels,
            messages,
            threads,
        } => run_seed(client, channels, messages, threads).await,
        BenchCommand::Burst {
            channel,
            count,
            concurrency,
        } => run_burst(client, channel, count, concurrency).await,
    }
}

fn build_channel_specs(count: usize) -> Vec<ChannelSpec> {
    let presets = [
        ChannelSpec {
            name: "general".to_string(),
            kind: ChannelKind::Public,
            topic: "Company-wide announcements and daily coordination",
            description: "Primary workspace channel for humans and agents.",
        },
        ChannelSpec {
            name: "engineering".to_string(),
            kind: ChannelKind::Public,
            topic: "Architecture, PR reviews, and Rust/Swift debugging",
            description: "Core engineering discussions, diffs, and CI traces.",
        },
        ChannelSpec {
            name: "infra-gcp".to_string(),
            kind: ChannelKind::Public,
            topic: "GKE clusters, Terraform plans, and incident alerts",
            description: "Infrastructure telemetry, rollouts, and approval prompts.",
        },
        ChannelSpec {
            name: "design-polish".to_string(),
            kind: ChannelKind::Public,
            topic: "macOS native typography, spacing, and visual QA",
            description: "UI screenshots, SwiftUI polish, and visual benchmarks.",
        },
        ChannelSpec {
            name: "random".to_string(),
            kind: ChannelKind::Public,
            topic: "Coffee, side projects, and off-topic banter",
            description: "Casual chat outside sprint work.",
        },
        ChannelSpec {
            name: "ops-private".to_string(),
            kind: ChannelKind::Private,
            topic: "On-call runbooks, deploys, and secrets rotation",
            description: "Private ops coordination and production approval gates.",
        },
    ];

    let mut specs = Vec::with_capacity(count);
    for idx in 0..count {
        if let Some(preset) = presets.get(idx) {
            specs.push(preset.clone());
        } else {
            specs.push(ChannelSpec {
                name: format!("bench-ch-{}", idx + 1),
                kind: ChannelKind::Public,
                topic: "Benchmark load-testing channel",
                description: "Generated channel for UI and throughput benchmarks.",
            });
        }
    }
    specs
}

async fn ensure_channels(
    client: &AltingClient,
    specs: &[ChannelSpec],
) -> Result<(Vec<String>, usize), Box<dyn std::error::Error>> {
    let existing = client.list_channels().await?.channels;
    let existing_by_name: HashMap<String, _> = existing
        .into_iter()
        .filter_map(|c| c.name.clone().map(|n| (n, c)))
        .collect();

    let mut names = Vec::with_capacity(specs.len());
    let mut created = 0usize;

    for spec in specs {
        if let Some(ch) = existing_by_name.get(&spec.name) {
            if !ch.is_member && ch.kind == ChannelKind::Public {
                let _ = client.join_channel(&spec.name).await;
            }
            names.push(spec.name.clone());
        } else {
            client
                .create_channel(&CreateChannelRequest {
                    name: spec.name.clone(),
                    kind: spec.kind,
                    topic: Some(spec.topic.to_string()),
                    description: Some(spec.description.to_string()),
                })
                .await?;
            created += 1;
            names.push(spec.name.clone());
        }
    }

    Ok((names, created))
}

async fn ensure_bots(
    client: &AltingClient,
    channel_names: &[String],
) -> Result<BotClients, Box<dyn std::error::Error>> {
    let existing = client.list_agents().await?.agents;
    let existing_by_handle: HashMap<String, PrincipalId> = existing
        .into_iter()
        .map(|a| (a.principal.handle, a.principal.id))
        .collect();

    let mut bots = BotClients {
        grok: None,
        claw_ops: None,
        bot_ids: Vec::new(),
    };

    if let Some(id) = existing_by_handle.get("grok") {
        bots.bot_ids.push(id.clone());
    } else {
        let res = client
            .create_agent(&CreateAgentRequest {
                handle: "grok".to_string(),
                display_name: Some("Grok".to_string()),
                description: Some("General-purpose engineering and code review bot".to_string()),
                read_scope: AgentReadScope::AllPublic,
                invoke_policy: AgentInvokePolicy::Everyone,
                trusted_callers: None,
                scopes: None,
            })
            .await?;
        bots.bot_ids.push(res.agent.principal.id);
        bots.grok = Some(client.with_token(res.token));
    }

    if let Some(id) = existing_by_handle.get("claw-ops") {
        bots.bot_ids.push(id.clone());
    } else {
        let res = client
            .create_agent(&CreateAgentRequest {
                handle: "claw-ops".to_string(),
                display_name: Some("Claw Ops".to_string()),
                description: Some("Owner-gated deployment and GCP operations bot".to_string()),
                read_scope: AgentReadScope::AllPublic,
                invoke_policy: AgentInvokePolicy::OwnerOnly,
                trusted_callers: None,
                scopes: None,
            })
            .await?;
        bots.bot_ids.push(res.agent.principal.id);
        bots.claw_ops = Some(client.with_token(res.token));
    }

    if channel_names.iter().any(|name| name == "ops-private") {
        for bot_id in &bots.bot_ids {
            let _ = client.invite_member("ops-private", bot_id).await;
        }
    }

    Ok(bots)
}

fn plan_thread_replies(total_messages: usize, requested_threads: usize) -> Vec<usize> {
    if requested_threads == 0 || total_messages < 4 {
        return Vec::new();
    }
    let max_threads = requested_threads.min(total_messages / 4);
    let mut plan = Vec::with_capacity(max_threads);
    let mut used_replies = 0usize;

    for idx in 0..max_threads {
        let desired = 3 + (idx % 3);
        let remaining_threads = max_threads - idx - 1;
        let roots_for_every_planned_thread = max_threads;
        let min_replies_for_threads_not_yet_planned = remaining_threads * 3;
        let min_reserve_for_rest =
            roots_for_every_planned_thread + min_replies_for_threads_not_yet_planned;
        let max_allowed = total_messages.saturating_sub(used_replies + min_reserve_for_rest);
        if max_allowed < 3 {
            break;
        }
        let replies = desired.min(max_allowed);
        used_replies += replies;
        plan.push(replies);
    }

    plan
}

fn sample_tool_trace_block(idx: usize) -> MessageBlock {
    let failed = idx % 7 == 0;
    MessageBlock::ToolTrace {
        title: if failed {
            "Staging smoke check (1 retry)".to_string()
        } else {
            "Workspace build & test pipeline".to_string()
        },
        status: if failed {
            TraceStatus::Failed
        } else {
            TraceStatus::Completed
        },
        steps: vec![
            ToolTraceStep {
                name: "cargo_check".to_string(),
                summary: "Checked protocol, server, client-core, cli".to_string(),
                duration_ms: Some(418),
                status: TraceStatus::Completed,
            },
            ToolTraceStep {
                name: "sqlite_fts_verify".to_string(),
                summary: "Verified WAL mode and messages_fts trigger sync".to_string(),
                duration_ms: Some(87),
                status: TraceStatus::Completed,
            },
            ToolTraceStep {
                name: if failed {
                    "gke_rollout_probe".to_string()
                } else {
                    "ui_perf_snapshot".to_string()
                },
                summary: if failed {
                    "Pod readiness timed out after 30s; rolled back revision".to_string()
                } else {
                    "Scroll frame p95 = 4.2ms across 600 items".to_string()
                },
                duration_ms: Some(642),
                status: if failed {
                    TraceStatus::Failed
                } else {
                    TraceStatus::Completed
                },
            },
        ],
    }
}

fn sample_diff_block() -> MessageBlock {
    MessageBlock::CodeArtifact {
        title: Some("Optimize message grouping & cache lookup".to_string()),
        path: Some("crates/client-core/src/cache.rs".to_string()),
        language: Some("diff".to_string()),
        is_diff: true,
        line_start: Some(118),
        content: "\
@@ -118,9 +118,12 @@ pub fn group_window_seconds(prev: &MessageView, curr: &MessageView) -> bool {
-    prev.author.id == curr.author.id && (curr.created_at - prev.created_at) < 120_000
+    if prev.author.id != curr.author.id || prev.thread_root_id != curr.thread_root_id {
+        return false;
+    }
+    let delta_ms = curr.created_at.saturating_sub(prev.created_at);
+    delta_ms < 300_000 && prev.blocks.is_empty()
 }"
        .to_string(),
    }
}

fn sample_code_artifact_block() -> MessageBlock {
    MessageBlock::CodeArtifact {
        title: Some("Automation health handler".to_string()),
        path: Some("apps/apple/Sources/AltingMac/AutomationServer.swift".to_string()),
        language: Some("swift".to_string()),
        is_diff: false,
        line_start: Some(1),
        content: "\
struct UiHealthResponse: Codable {
    let ok: Bool
    let port: UInt16
    let workspaces: Int
}"
        .to_string(),
    }
}

fn sample_checklist_block(channel: &str) -> MessageBlock {
    MessageBlock::TaskChecklist {
        title: Some(format!("Release readiness checklist (#{channel})")),
        steps: vec![
            ChecklistItem {
                id: "chk-1".to_string(),
                label: "Run SQLite migration & FTS5 integrity check".to_string(),
                status: ChecklistStatus::Done,
            },
            ChecklistItem {
                id: "chk-2".to_string(),
                label: "Verify WebSocket gap-free reconnect under burst".to_string(),
                status: ChecklistStatus::Done,
            },
            ChecklistItem {
                id: "chk-3".to_string(),
                label: "Capture dark & light Mac UI screenshots".to_string(),
                status: ChecklistStatus::InProgress,
            },
            ChecklistItem {
                id: "chk-4".to_string(),
                label: "Tag v0.4.2 and publish release notes".to_string(),
                status: ChecklistStatus::Pending,
            },
        ],
    }
}

fn build_channel_messages(channel: &str, count: usize) -> Vec<PlannedMessage> {
    let conversational_snippets = [
        "**Quick status:** local SQLite cache warmed up cleanly, zero frame drops on initial load.",
        "I pushed a follow-up patch using `client_nonce` deduplication — check [the architecture doc](https://example.com/alting/architecture) for details.",
        "Confirmed on `arm64`: `AltingMac` launches in ~280ms with `--automation-port 18088`.",
        "Can someone review the **thread drawer** padding? Left inset looks slightly tighter than the timeline.",
        "Running `alting bench burst --count 100` against `127.0.0.1:8080` right now.",
        "Look at the `MessageBlock` spacing when a `ToolTrace` sits right below an inline code paragraph.",
        "**Heads up:** rotating staging tokens at 17:00 UTC; bots with `owner_only` policy stay unaffected.",
        "Here is the Rust handler snippet we landed earlier:\n```rust\nlet head_seq = state.hub.current_seq();\nlet res = client.wait_events(&WaitEventsQuery { after_seq: Some(head_seq), ..Default::default() }).await?;\n```",
        "And the corresponding SwiftUI observer hook:\n```swift\n@MainActor\nfunc selectChannel(_ id: String) async {\n    await workspace.selectChannel(id)\n}\n```",
        "Nice — `p95` stayed under `12ms` even with 600 seeded messages across 6 channels.",
    ];

    let mut out = Vec::with_capacity(count);
    let mut idx = 0usize;
    let authors = [AuthorRole::Human, AuthorRole::Grok, AuthorRole::ClawOps];

    while out.len() < count {
        let burst_len = (2 + (idx % 3)).min(count - out.len());
        let author = authors[(idx / 2) % authors.len()];

        for step in 0..burst_len {
            let global_i = out.len();
            let mut blocks = Vec::new();
            let body = if global_i == 0 {
                format!(
                    "Welcome to **#{channel}**! Seeding realistic history with `MessageBlock` cards, threads, and [Alting docs](https://example.com/alting)."
                )
            } else if step == burst_len - 1 && global_i % 19 == 3 {
                blocks.push(sample_tool_trace_block(global_i));
                format!(
                    "**@{agent}** finished automated checks in `#{channel}` (run #{global_i}).",
                    agent = match author {
                        AuthorRole::ClawOps => "claw-ops",
                        _ => "grok",
                    }
                )
            } else if step == burst_len - 1 && global_i % 23 == 7 {
                blocks.push(sample_diff_block());
                "Proposed diff for **author burst grouping** in `cache.rs` — PTAL:".to_string()
            } else if step == burst_len - 1 && global_i % 29 == 11 {
                blocks.push(sample_code_artifact_block());
                "Extracted `UiHealthResponse` helper for the automation endpoint.".to_string()
            } else if step == burst_len - 1 && global_i % 31 == 13 {
                blocks.push(sample_checklist_block(channel));
                format!("Tracking rollout tasks for **#{channel}** in this checklist:")
            } else {
                let snippet = conversational_snippets[(global_i + idx) % conversational_snippets.len()];
                if step == 0 {
                    format!("[#{channel} #{global_i}] {snippet}")
                } else {
                    snippet.to_string()
                }
            };

            out.push(PlannedMessage {
                author,
                body,
                blocks,
            });
        }
        idx += 1;
    }

    out
}

async fn send_interactive_prompts(
    human_client: &AltingClient,
    bots: &BotClients,
    channel_names: &[String],
    sent_messages: &mut Vec<(String, MessageView)>,
) -> Result<usize, Box<dyn std::error::Error>> {
    if channel_names.is_empty() {
        return Ok(0);
    }

    let primary_channel = channel_names
        .iter()
        .find(|n| n.as_str() == "infra-gcp")
        .or_else(|| channel_names.first())
        .cloned()
        .unwrap();
    let secondary_channel = channel_names
        .iter()
        .find(|n| n.as_str() == "general")
        .unwrap_or(&primary_channel)
        .clone();

    let prompt_sender = bots.claw_ops.as_ref().unwrap_or(human_client);
    let mut created = 0usize;

    let pending_prompt = prompt_sender
        .create_prompt(&CreatePromptRequest {
            channel: primary_channel.clone(),
            thread_root_id: None,
            question: "Approve production GKE rollout for `alting-server` v0.4.2?".to_string(),
            style: PromptStyle::ApproveDeny,
            options: vec![
                PromptOption {
                    id: "approve".to_string(),
                    label: "Approve rollout".to_string(),
                    description: Some("Roll out to us-central1 canary then 100%".to_string()),
                    style: Some("primary".to_string()),
                },
                PromptOption {
                    id: "deny".to_string(),
                    label: "Hold deploy".to_string(),
                    description: Some("Keep current revision active".to_string()),
                    style: Some("danger".to_string()),
                },
            ],
            allow_comment: true,
            target_principal: None,
            expires_in_secs: None,
        })
        .await?;
    created += 1;
    if let Ok(thread) = human_client.get_thread(&pending_prompt.message_id, Some(1)).await {
        sent_messages.push((primary_channel.clone(), thread.root_message));
    }

    let resolved_prompt = prompt_sender
        .create_prompt(&CreatePromptRequest {
            channel: secondary_channel.clone(),
            thread_root_id: None,
            question: "Select benchmark target profile for Mac UI verification".to_string(),
            style: PromptStyle::Buttons,
            options: vec![
                PromptOption {
                    id: "ship_it".to_string(),
                    label: "Run 600-msg profile".to_string(),
                    description: None,
                    style: Some("primary".to_string()),
                },
                PromptOption {
                    id: "smoke".to_string(),
                    label: "Smoke only".to_string(),
                    description: None,
                    style: None,
                },
            ],
            allow_comment: true,
            target_principal: None,
            expires_in_secs: None,
        })
        .await?;
    created += 1;

    let _ = human_client
        .resolve_prompt(
            &resolved_prompt.id,
            &ResolvePromptRequest {
                selected_options: vec!["ship_it".to_string()],
                comment: Some("Verified p95 latency < 12ms; looks good.".to_string()),
            },
        )
        .await;

    if let Ok(thread) = human_client
        .get_thread(&resolved_prompt.message_id, Some(1))
        .await
    {
        sent_messages.push((secondary_channel, thread.root_message));
    }

    Ok(created)
}

async fn run_seed(
    client: AltingClient,
    channels: usize,
    messages: usize,
    threads: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    if channels == 0 {
        return Err("--channels must be at least 1".into());
    }

    let start = Instant::now();
    let specs = build_channel_specs(channels);
    let (channel_names, channels_created) = ensure_channels(&client, &specs).await?;
    let bots = Arc::new(ensure_bots(&client, &channel_names).await?);

    if messages == 0 {
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let summary = SeedSummary {
            channels_created,
            messages_sent: 0,
            threads_populated: 0,
            elapsed_ms,
            msgs_per_sec: 0.0,
        };
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }

    let thread_plan = plan_thread_replies(messages, threads);
    let total_replies: usize = thread_plan.iter().sum();
    let prompt_slots = if messages >= 12 { 2 } else { 0 };
    let top_level_count = messages.saturating_sub(total_replies + prompt_slots);

    let mut per_channel_counts = vec![0usize; channel_names.len()];
    for i in 0..top_level_count {
        per_channel_counts[i % channel_names.len()] += 1;
    }

    let sem = Arc::new(Semaphore::new(MAX_SEED_CONCURRENCY));
    let mut channel_join = JoinSet::new();

    for (idx, channel_name) in channel_names.iter().enumerate() {
        let count = per_channel_counts[idx];
        if count == 0 {
            continue;
        }
        let permit_sem = Arc::clone(&sem);
        let human = client.clone();
        let bots_ref = Arc::clone(&bots);
        let ch = channel_name.clone();

        channel_join.spawn(async move {
            let _permit = permit_sem
                .acquire_owned()
                .await
                .map_err(|e| format!("semaphore error: {e}"))?;
            let planned = build_channel_messages(&ch, count);
            let mut sent = Vec::with_capacity(planned.len());
            for item in planned {
                let sender = bots_ref.client_for(item.author, &human);
                let msg = sender
                    .send_message(
                        &ch,
                        &SendMessageRequest {
                            body: item.body,
                            thread_root_id: None,
                            client_nonce: None,
                            blocks: item.blocks,
                        },
                    )
                    .await
                    .map_err(|e| format!("send to #{ch} failed: {e}"))?;
                sent.push((ch.clone(), msg));
            }
            Ok::<_, String>(sent)
        });
    }

    let mut all_top_level: Vec<(String, MessageView)> = Vec::with_capacity(top_level_count + 2);
    while let Some(res) = channel_join.join_next().await {
        let channel_msgs = res??;
        all_top_level.extend(channel_msgs);
    }

    let mut messages_sent = all_top_level.len();

    if prompt_slots > 0 {
        messages_sent +=
            send_interactive_prompts(&client, &bots, &channel_names, &mut all_top_level).await?;
    }

    let mut meta_join = JoinSet::new();
    let mut pinned_channels = std::collections::HashSet::new();
    let reactions = ["👍", "🚀", "👀", "✅", "🔥"];

    for (idx, (ch, msg)) in all_top_level.iter().enumerate() {
        let should_pin = !pinned_channels.contains(ch) || !msg.blocks.is_empty() && idx % 17 == 0;
        if should_pin {
            pinned_channels.insert(ch.clone());
            let c = client.clone();
            let msg_id = msg.id.clone();
            let permit_sem = Arc::clone(&sem);
            meta_join.spawn(async move {
                let _permit = permit_sem
                    .acquire_owned()
                    .await
                    .map_err(|e| format!("semaphore error: {e}"))?;
                c.pin_message(&msg_id)
                    .await
                    .map_err(|e| format!("pin failed: {e}"))
            });
        }

        if idx % 7 == 0 {
            let emoji = reactions[idx % reactions.len()].to_string();
            let sender = if idx % 2 == 0 {
                client.clone()
            } else {
                bots.grok.as_ref().unwrap_or(&client).clone()
            };
            let msg_id = msg.id.clone();
            let permit_sem = Arc::clone(&sem);
            meta_join.spawn(async move {
                let _permit = permit_sem
                    .acquire_owned()
                    .await
                    .map_err(|e| format!("semaphore error: {e}"))?;
                sender
                    .add_reaction(&msg_id, &emoji)
                    .await
                    .map(|_| ())
                    .map_err(|e| format!("reaction failed: {e}"))
            });
        }
    }

    while let Some(res) = meta_join.join_next().await {
        res??;
    }

    let mut thread_join = JoinSet::new();
    let mut threads_populated = 0usize;

    if !thread_plan.is_empty() && !all_top_level.is_empty() {
        let stride = (all_top_level.len() / thread_plan.len()).max(1);
        for (t_idx, &reply_count) in thread_plan.iter().enumerate() {
            let root_idx = (t_idx * stride) % all_top_level.len();
            let (ch, root_msg) = &all_top_level[root_idx];
            let ch = ch.clone();
            let root_id: MessageId = root_msg.id.clone();
            let human = client.clone();
            let bots_ref = Arc::clone(&bots);
            let permit_sem = Arc::clone(&sem);

            thread_join.spawn(async move {
                let _permit = permit_sem
                    .acquire_owned()
                    .await
                    .map_err(|e| format!("semaphore error: {e}"))?;
                let reply_authors = [AuthorRole::Grok, AuthorRole::Human, AuthorRole::ClawOps];
                for r in 0..reply_count {
                    let role = reply_authors[(t_idx + r) % reply_authors.len()];
                    let sender = bots_ref.client_for(role, &human);
                    let mut blocks = Vec::new();
                    let body = if r == 0 && t_idx % 4 == 0 {
                        blocks.push(sample_tool_trace_block(t_idx + r));
                        format!("Thread trace #{t_idx}: checked logs and reproduced cleanly.")
                    } else if r == 1 {
                        format!(
                            "Thread reply {}/{}: verified `thread_root_id` rendering with **Markdown**.",
                            r + 1,
                            reply_count
                        )
                    } else {
                        format!(
                            "Follow-up {}/{}: looks ready to ship once CI finishes.",
                            r + 1,
                            reply_count
                        )
                    };
                    sender
                        .send_message(
                            &ch,
                            &SendMessageRequest {
                                body,
                                thread_root_id: Some(root_id.clone()),
                                client_nonce: None,
                                blocks,
                            },
                        )
                        .await
                        .map_err(|e| format!("thread reply failed: {e}"))?;
                }
                Ok::<_, String>(reply_count)
            });
        }
    }

    while let Some(res) = thread_join.join_next().await {
        let sent_replies = res??;
        messages_sent += sent_replies;
        threads_populated += 1;
    }

    let elapsed_ms = start.elapsed().as_millis() as u64;
    let secs = (elapsed_ms as f64 / 1000.0).max(0.001);
    let msgs_per_sec = ((messages_sent as f64 / secs) * 100.0).round() / 100.0;

    let summary = SeedSummary {
        channels_created,
        messages_sent,
        threads_populated,
        elapsed_ms,
        msgs_per_sec,
    };
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

fn percentile_ms(sorted: &[f64], quantile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * quantile).round() as usize;
    let clamped = idx.min(sorted.len() - 1);
    (sorted[clamped] * 100.0).round() / 100.0
}

async fn run_burst(
    client: AltingClient,
    channel: String,
    count: usize,
    concurrency: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    if count == 0 {
        let summary = BurstSummary {
            count: 0,
            elapsed_ms: 0,
            msgs_per_sec: 0.0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            max_ms: 0.0,
        };
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }

    let concurrency = concurrency.max(1);
    let sem = Arc::new(Semaphore::new(concurrency));
    let start = Instant::now();
    let mut join = JoinSet::new();

    for i in 0..count {
        let c = client.clone();
        let ch = channel.clone();
        let permit_sem = Arc::clone(&sem);
        join.spawn(async move {
            let _permit = permit_sem
                .acquire_owned()
                .await
                .map_err(|e| format!("semaphore error: {e}"))?;
            let req_start = Instant::now();
            c.send_message(
                &ch,
                &SendMessageRequest {
                    body: format!("bench burst message #{i} (`concurrency={concurrency}`)"),
                    thread_root_id: None,
                    client_nonce: None,
                    blocks: Vec::new(),
                },
            )
            .await
            .map_err(|e| format!("burst message #{i} failed: {e}"))?;
            Ok::<f64, String>(req_start.elapsed().as_secs_f64() * 1000.0)
        });
    }

    let mut latencies = Vec::with_capacity(count);
    while let Some(res) = join.join_next().await {
        latencies.push(res??);
    }

    latencies.sort_by(|a, b| a.total_cmp(b));
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let secs = (elapsed_ms as f64 / 1000.0).max(0.001);
    let msgs_per_sec = ((count as f64 / secs) * 100.0).round() / 100.0;
    let max_ms = latencies
        .last()
        .copied()
        .map(|v| (v * 100.0).round() / 100.0)
        .unwrap_or(0.0);

    let summary = BurstSummary {
        count,
        elapsed_ms,
        msgs_per_sec,
        p50_ms: percentile_ms(&latencies, 0.50),
        p95_ms: percentile_ms(&latencies, 0.95),
        max_ms,
    };
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_thread_replies_keeps_a_root_and_three_replies_for_each_later_thread() {
        for (total_messages, requested_threads) in [(16, 4), (17, 4), (20, 4)] {
            let plan = plan_thread_replies(total_messages, requested_threads);
            let threads_that_fit = requested_threads.min(total_messages / 4);
            assert_eq!(plan.len(), threads_that_fit, "{total_messages}");
            let mut replies_already_planned = 0usize;
            for (idx, &replies) in plan.iter().enumerate() {
                assert!(replies >= 3, "{total_messages} thread {idx}");
                let later_threads = plan.len() - idx - 1;
                let messages_needed =
                    replies_already_planned + replies + plan.len() + later_threads * 3;
                assert!(
                    total_messages >= messages_needed,
                    "{total_messages} thread {idx} took {replies}"
                );
                replies_already_planned += replies;
            }
        }
    }

    #[test]
    fn thread_reply_plan_respects_budget_and_reply_bounds() {
        let plan = plan_thread_replies(600, 25);
        assert_eq!(plan.len(), 25);
        assert!(plan.iter().all(|&r| (3..=5).contains(&r)));
        let total_replies: usize = plan.iter().sum();
        assert!(total_replies <= 600 - 25);

        let small = plan_thread_replies(10, 25);
        assert_eq!(small.len(), 2);
        let small_replies: usize = small.iter().sum();
        assert!(small_replies + small.len() <= 10);

        assert!(plan_thread_replies(3, 5).is_empty());
        assert!(plan_thread_replies(100, 0).is_empty());
    }

    #[test]
    fn channel_specs_include_presets_and_overflow() {
        let six = build_channel_specs(6);
        let names: Vec<_> = six.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "general",
                "engineering",
                "infra-gcp",
                "design-polish",
                "random",
                "ops-private"
            ]
        );
        assert_eq!(six[5].kind, ChannelKind::Private);

        let eight = build_channel_specs(8);
        assert_eq!(eight.len(), 8);
        assert_eq!(eight[6].name, "bench-ch-7");
        assert_eq!(eight[7].name, "bench-ch-8");
    }

    #[test]
    fn percentile_computation_handles_empty_and_sorted_latencies() {
        assert_eq!(percentile_ms(&[], 0.95), 0.0);
        let samples = vec![1.0, 2.0, 3.0, 4.0, 10.0];
        assert_eq!(percentile_ms(&samples, 0.50), 3.0);
        assert_eq!(percentile_ms(&samples, 0.95), 10.0);
    }

    #[test]
    fn channel_messages_produce_bursts_and_rich_blocks() {
        let msgs = build_channel_messages("engineering", 80);
        assert_eq!(msgs.len(), 80);
        assert!(msgs
            .iter()
            .any(|m| matches!(m.blocks.first(), Some(MessageBlock::ToolTrace { .. }))));
        assert!(msgs.iter().any(|m| matches!(
            m.blocks.first(),
            Some(MessageBlock::CodeArtifact { is_diff: true, .. })
        )));
        assert!(msgs.iter().any(|m| matches!(
            m.blocks.first(),
            Some(MessageBlock::TaskChecklist { .. })
        )));
        assert!(msgs.iter().any(|m| m.body.contains("```rust")));
        assert!(msgs.iter().any(|m| m.body.contains("```swift")));
    }
}
