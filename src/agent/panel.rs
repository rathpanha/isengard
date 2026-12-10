//! Right-hand Agent panel: transcript + prompt box for one folder/workspace.
//!
//! One panel per folder/workspace (the app keeps them in a map). The panel
//! owns its [`AgentConnection`], transcript and chat index. Switching away
//! suspends it: a running turn finishes in the background, then the agent
//! process stops; the transcript stays so coming back resumes the chat without
//! a replay. Anything that touches editor state (file reads/writes, login in
//! the terminal, hiding, persisting the chat index) is an [`AgentPanelEvent`].

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex,
    input::{
        InlineToken, InlineTokenContext, InlineTokenSpan, Input, InputContent, InputEvent,
        InputState, Textarea, TextareaState,
    },
    list::ListItem,
    message::{Message, MessageAlignment, MessageContent},
    message_scroller::{MessageScroller, MessageScrollerState},
    popover::{Popover, PopoverState},
    progress::Progress,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    switch::Switch,
    text::{TextView, TextViewState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

#[cfg(test)]
use crate::acp::schema::ToolCallUpdateFields;
use crate::acp::schema::{
    AvailableCommand, CompactionStatus, ContentBlock, PermissionOption, PermissionOptionId,
    PermissionOptionKind, PlanEntry, PlanEntryStatus, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOptions, SessionModeState, SessionUpdate,
    StateUpdate, StopReason, TextContent, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolKind,
};
use crate::acp::{
    self, AgentConnection, AgentEvent, AgentInfo, AgentLaunch, BuiltinAgent, CLAUDE_AGENT_NAME,
    CURSOR_AGENT_NAME, CURSOR_COMMAND, CreatePlanAsk, CursorCreatePlanOutcome,
    CursorPlanTodoStatus, FileRead, FileWrite, LoginMethod, PermissionAsk, Resolved, SessionOpen,
    SilentConfigValue, builtin_agent,
};
use crate::agent::limits;
use crate::agent::mention::{self, MAX_MENTION_HITS, MentionHit, MentionQuery};
use crate::agent::prompt::{
    self, Attachment, MAX_ATTACHMENTS, PromptCaps, display_user_message, image_from_bytes,
    image_from_path,
};
use crate::agent::slash::{self, MAX_SLASH_HITS, SlashQuery};
use crate::config::{
    AgentChat, AgentFileChange, AgentFileChangesCard, AgentPrefValue, AgentPrefs, AgentSettings,
    MAX_AGENT_CHATS,
};
use crate::editor::document;
use crate::file_tree::{material_icon, tree_icon};
use crate::git::{line_change_counts, snapshot_dirty_contents, worktree_deltas_since_turn};
use crate::terminal::pty::TerminalCommand;
use crate::theme;
use crate::ui::components::center_dialog;
use crate::ui::file_tree::TreeEntryDrag;
use crate::ui::tab_drag::EditorTabDrag;

/// Side effects the app performs for the panel.
pub enum AgentPanelEvent {
    ReadFile(FileRead),
    WriteFile(FileWrite),
    /// Run the agent's login command in a terminal tab.
    Login {
        title: String,
        command: TerminalCommand,
    },
    /// Open the OS file picker and attach the chosen paths.
    AttachFromDisk,
    /// Attach a path as a chip (paperclip, paste, or drag-drop from tree /
    /// editor tab / OS explorer). `@` mentions stay inline in the prompt.
    AttachPath(PathBuf),
    /// Open these paths in editor tabs (file-change summary row click).
    OpenPaths(Vec<PathBuf>),
    /// Claude asked to approve a plan — open its markdown file in a rendered
    /// preview tab.
    OpenPlan(PathBuf),
    /// Agent changed the worktree (write / edit / delete / shell) — refresh Git.
    WorkspaceTouched,
    Hide,
    /// Chat index or active chat changed — persist it for this workspace.
    ChatsChanged,
    /// User picked a Mode / Model / … — persist [`AgentPanel::prefs`].
    PrefsChanged,
    /// User changed [`AgentSettings`] (e.g. utility / silent model) — persist
    /// global `config.json` `agent`.
    SettingsChanged,
    /// A tool is waiting for approval (the app toasts if this panel is in
    /// the background).
    PermissionRequested,
    /// Silent commit-message turn finished with a draft for Source Control.
    CommitSuggestReady {
        root: PathBuf,
        message: String,
    },
    /// Silent commit-message turn failed / was cancelled.
    CommitSuggestFailed {
        root: PathBuf,
    },
    /// [`AgentPanel::can_silent_prompt`] may have flipped (Source Control Claude Suggest).
    PromptabilityChanged,
    /// User picked Claude or Cursor — remount the panel under that slot.
    SwitchAgent(BuiltinAgent),
}

#[derive(Clone)]
enum Status {
    /// Not connected yet (or no folder open).
    Idle,
    /// Built-in agents, no chats yet — user picks Claude or Cursor.
    PickAgent,
    NotInstalled,
    Installing,
    Starting,
    /// Connected; creating / loading / resuming a chat.
    Opening,
    Ready,
    /// Workspace in the background and idle: agent stopped, transcript kept.
    Suspended,
    LoginRequired(Vec<LoginMethod>),
    Failed(SharedString),
}

struct PendingPermission {
    options: Vec<PermissionOption>,
    reply: flume::Sender<Option<PermissionOptionId>>,
}

struct ToolEntry {
    id: ToolCallId,
    title: SharedString,
    kind: ToolKind,
    status: ToolCallStatus,
    location: Option<PathBuf>,
    permission: Option<PendingPermission>,
}

/// One file touched this turn (writes + deletes), shown in the summary card.
struct PendingFileChange {
    path: PathBuf,
    /// Content before the first touch this turn.
    baseline: String,
    latest: String,
    deleted: bool,
}

/// Row in the end-of-turn file-change summary.
#[derive(Clone)]
struct FileChangeRow {
    path: PathBuf,
    added: u32,
    removed: u32,
    deleted: bool,
}

impl FileChangeRow {
    fn stored(&self) -> AgentFileChange {
        AgentFileChange {
            path: self.path.clone(),
            added: self.added,
            removed: self.removed,
            deleted: self.deleted,
        }
    }

    fn from_stored(row: AgentFileChange) -> Self {
        Self {
            path: row.path,
            added: row.added,
            removed: row.removed,
            deleted: row.deleted,
        }
    }
}

impl PendingFileChange {
    fn row(&self) -> FileChangeRow {
        let (added, removed) = if self.deleted {
            (0, line_change_counts(&self.baseline, "").1)
        } else {
            line_change_counts(&self.baseline, &self.latest)
        };
        FileChangeRow {
            path: self.path.clone(),
            added,
            removed,
            deleted: self.deleted,
        }
    }
}

/// Thumbnail source for an attached image (path preferred; paste is in-memory).
#[derive(Clone)]
enum ImageThumb {
    Path(PathBuf),
    Memory(std::sync::Arc<Image>),
}

/// File/folder/image chip shown inside a user bubble (not the `@name` text dump).
#[derive(Clone)]
struct UserRef {
    /// Basename (folders keep a trailing `/`).
    name: SharedString,
    /// Full path for Material icons (`tree_icon`); empty when paste-only image.
    path: PathBuf,
    is_dir: bool,
    /// Terminal (or other) snippet — Lucide terminal icon instead of Material path.
    snippet: bool,
    /// When set, render a small preview instead of a file/folder icon.
    thumb: Option<ImageThumb>,
    /// Byte offset in the bubble text where the user typed this ref (inline
    /// `@` token); `None` → shown after the text.
    at: Option<usize>,
}

enum Entry {
    User {
        text: SharedString,
        refs: Vec<UserRef>,
    },
    Agent(Entity<TextViewState>),
    Thought(Entity<TextViewState>),
    Tool(ToolEntry),
    /// Nested Agent / Explore / Task child — progress while the main turn waits.
    Subagent(SubagentEntry),
    Plan(Vec<PlanEntry>),
    /// Cursor `cursor/create_plan` — markdown plan + Build it / Reject.
    CursorPlan(CursorPlanEntry),
    /// Collapsible end-of-turn summary of files the agent wrote/deleted.
    FileChanges {
        files: Vec<FileChangeRow>,
        expanded: bool,
    },
    Notice {
        text: SharedString,
        error: bool,
    },
}

struct CursorPlanEntry {
    tool_call_id: String,
    name: Option<SharedString>,
    overview: Option<SharedString>,
    plan: Entity<TextViewState>,
    /// The plan opened in an editor tab, so the card shows only the actions.
    in_editor: bool,
    todos: Vec<(SharedString, CursorPlanTodoStatus)>,
    /// `None` after Build / Reject / cancel.
    reply: Option<flume::Sender<CursorCreatePlanOutcome>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubagentWork {
    Running,
    RequiresAction,
    Idle,
    Unknown,
}

struct SubagentEntry {
    /// Child ACP session id.
    id: String,
    title: SharedString,
    description: Option<SharedString>,
    work: SubagentWork,
    /// Latest tool title / short status from the child's own session stream.
    activity: Option<SharedString>,
}

fn user_refs_from(attachments: &[Attachment], thumbs: &[Option<ImageThumb>]) -> Vec<UserRef> {
    attachments
        .iter()
        .enumerate()
        .map(|(ix, a)| {
            let thumb = thumbs.get(ix).and_then(|t| t.clone());
            match a {
                Attachment::File { path, .. } => {
                    let is_dir = path.is_dir();
                    let mut name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    if is_dir && !name.ends_with('/') {
                        name.push('/');
                    }
                    UserRef {
                        name: name.into(),
                        path: path.clone(),
                        is_dir,
                        snippet: false,
                        thumb,
                        at: None,
                    }
                }
                Attachment::Snippet { label, .. } => UserRef {
                    name: label.clone().into(),
                    path: PathBuf::new(),
                    is_dir: false,
                    snippet: true,
                    thumb,
                    at: None,
                },
                Attachment::Image { label, path, .. } => UserRef {
                    name: label.clone().into(),
                    path: path.clone().unwrap_or_default(),
                    is_dir: false,
                    snippet: false,
                    thumb,
                    at: None,
                },
            }
        })
        .collect()
}

/// Bubble chips for inline `@` tokens, each tagged with where it sits in
/// [`text_without_tokens`]'s output.
fn user_refs_from_mention_tokens(raw: &str, tokens: &[InlineTokenSpan]) -> Vec<UserRef> {
    let mut spans: Vec<_> = tokens.iter().collect();
    spans.sort_by_key(|s| s.range().start);
    let mut joined = String::new();
    let mut cursor = 0;
    let mut out = Vec::new();
    for span in spans {
        let range = span.range();
        if range.start < cursor || range.end > raw.len() {
            continue;
        }
        let seg = raw[cursor..range.start]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !seg.is_empty() {
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(&seg);
        }
        cursor = range.end;
        let path = PathBuf::from(span.token().id().as_ref());
        let is_dir = path.is_dir();
        let thumb = document::is_image(&path).then(|| ImageThumb::Path(path.clone()));
        out.push(UserRef {
            name: span.token().label().clone(),
            path,
            is_dir,
            snippet: false,
            thumb,
            at: Some(joined.len()),
        });
    }
    out
}

/// Prompt text with inline-token backing strings removed (attachments carry them).
fn text_without_tokens(text: &str, tokens: &[InlineTokenSpan]) -> String {
    let mut out = text.to_owned();
    for span in tokens.iter().rev() {
        let range = span.range();
        if range.end <= out.len() {
            out.replace_range(range, "");
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One file/folder/image/snippet chip inside a user bubble.
fn render_user_ref(ix: usize, rix: usize, r: &UserRef, cx: &App) -> AnyElement {
    let theme = cx.theme();
    // Images: thumb only (no Lucide, no "@name").
    if let Some(thumb) = &r.thumb {
        // Typed inline → same line-height square as in the composer.
        let size = if r.at.is_some() { px(20.) } else { px(40.) };
        return render_image_thumb(
            thumb,
            SharedString::from(format!("agent-ref-img-{ix}-{rix}")),
            theme.border,
            size,
            r.at.is_some().then_some(theme.radius),
        );
    }
    // Files/folders: Material icon + basename; snippets (terminal): Lucide terminal.
    let icon = if r.snippet {
        Icon::new(LucideIcon::SquareTerminal)
            .text_color(theme.muted_foreground)
            .into_any_element()
    } else {
        material_path_icon(&r.path, r.is_dir, false, cx)
    };
    h_flex()
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.35))
        .text_xs()
        .child(icon)
        .child(div().min_w_0().truncate().child(r.name.clone()))
        .into_any_element()
}

/// Inline `@` chip inside the composer Textarea (Material icon or image thumb).
fn render_mention_token(ctx: &InlineTokenContext, roots: &[PathBuf], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let path = PathBuf::from(ctx.token().id().as_ref());
    let h = ctx.line_height();
    if document::is_image(&path) {
        return div()
            .id(SharedString::from(format!(
                "agent-inline-img-{}",
                path.display()
            )))
            .h(h)
            .w(h)
            .min_w(h)
            .min_h(h)
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(if ctx.is_selected() {
                theme.selection.alpha(1.)
            } else {
                theme.border
            })
            .child(
                img(path)
                    .id("agent-inline-img-src")
                    .object_fit(ObjectFit::Cover)
                    .size_full(),
            )
            .into_any_element();
    }
    let is_dir = path.is_dir();
    let is_root = roots.iter().any(|r| r == &path);
    // Material icons (same as the tree) — Kit InputToken only takes Lucide Icon.
    div()
        .id(SharedString::from(format!(
            "agent-inline-tok-{}",
            path.display()
        )))
        .flex()
        .items_center()
        .gap_1()
        .px_1()
        .h(h)
        .max_w(ctx.available_width())
        .rounded(theme.radius)
        .border_1()
        .map(|this| {
            if ctx.is_selected() {
                this.bg(theme.selection)
                    .border_color(theme.selection.alpha(1.))
            } else {
                this.bg(theme.muted).border_color(theme.border)
            }
        })
        .text_color(theme.foreground)
        .when(ctx.is_disabled(), |this| this.opacity(0.5))
        .child(material_path_icon(&path, is_dir, is_root, cx))
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .child(ctx.token().label().clone()),
        )
        .into_any_element()
}

/// Material file/folder icon (same as the explorer tree).
fn material_path_icon(path: &Path, is_dir: bool, is_root: bool, cx: &App) -> AnyElement {
    tree_icon(path, is_dir, false, is_root, cx.theme().is_dark())
}

fn thumb_for_attachment(attachment: &Attachment) -> Option<ImageThumb> {
    match attachment {
        Attachment::Image {
            path: Some(path), ..
        } => Some(ImageThumb::Path(path.clone())),
        Attachment::Image { mime, data_b64, .. } => {
            let format = ImageFormat::from_mime_type(mime)?;
            let bytes =
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data_b64)
                    .ok()?;
            Some(ImageThumb::Memory(std::sync::Arc::new(Image::from_bytes(
                format, bytes,
            ))))
        }
        Attachment::File { path, .. } if document::is_image(path) => {
            Some(ImageThumb::Path(path.clone()))
        }
        _ => None,
    }
}

/// Small square preview for an attached image (composer chips + user bubble).
fn render_image_thumb(
    thumb: &ImageThumb,
    id: SharedString,
    border: Hsla,
    size: Pixels,
    radius: Option<Pixels>,
) -> AnyElement {
    let img_el = match thumb {
        ImageThumb::Path(path) => img(path.clone()),
        ImageThumb::Memory(image) => img(image.clone()),
    };
    div()
        .w(size)
        .h(size)
        .min_w(size)
        .min_h(size)
        .flex_shrink_0()
        .overflow_hidden()
        .when_some(radius, |this, r| this.rounded(r))
        .border_1()
        .border_color(border)
        .child(img_el.id(id).object_fit(ObjectFit::Cover).size_full())
        .into_any_element()
}

/// Inputs for [`AgentPanel::new`] (keeps the constructor under clippy's
/// argument-count lint).
pub struct AgentPanelOpen {
    pub roots: Vec<PathBuf>,
    pub settings: AgentSettings,
    pub chats: Vec<AgentChat>,
    pub active: Option<String>,
    pub prefs: AgentPrefs,
    pub awaiting_pick: bool,
}

pub struct AgentPanel {
    settings: AgentSettings,
    /// Workspace roots: the agent runs in the first, sees all of them.
    roots: Vec<PathBuf>,
    /// Roots changed during a turn: reconnect once it ends.
    reconnect_after_turn: bool,
    status: Status,
    agent_name: SharedString,
    info: Option<AgentInfo>,
    launch: Option<AgentLaunch>,
    connection: Option<AgentConnection>,
    /// ACP `authenticate` ids to run on the next connect (after CLI login).
    pending_auth_ids: Vec<String>,
    /// Bumped per connection so events from a dropped one are ignored.
    generation: u64,
    turn_running: bool,
    /// True while a `render_bottom_select` menu is open — the settings popover's
    /// outside-click dismiss ignores clicks that land in that detached menu.
    nested_menu_open: Rc<Cell<bool>>,
    /// Prompts typed while a turn (or silent job) is running — drained FIFO
    /// when the current turn ends. User bubbles are already in `entries`.
    outbound: VecDeque<QueuedPrompt>,
    /// In the background with a turn running: stop the agent when it ends.
    suspend_after_turn: bool,
    /// Chats started here, newest first (persisted by the app).
    chats: Vec<AgentChat>,
    /// Chat shown in the panel (`None` = a new chat not yet prompted).
    active: Option<String>,
    /// Session the open connection is on; updates for others are dropped.
    session: Option<String>,
    /// What is being opened while `Status::Opening`.
    opening: Option<SessionOpen>,
    /// Opens sent but not answered. The agent answers in order, so only the
    /// last answer counts (the user may click another chat mid-load).
    opens_in_flight: usize,
    /// Which chat `entries` belongs to (lets a reconnect resume, not replay).
    transcript_of: Option<String>,
    /// Plain-text transcripts for AI titles (survives switching chats this session).
    title_transcripts: HashMap<String, String>,
    /// After loading a non-active chat, run Generate once entries land.
    pending_title: Option<String>,
    /// Improved composer draft waiting for `render` (needs `Window` for set_value).
    pending_improve: Option<String>,
    /// The open Rename dialog's Generate state (see [`RenameDialog`]).
    rename_dialog: Option<RenameDialog>,
    /// New chats get a first-prompt placeholder title; after the first real
    /// turn we run a silent title turn once (cleared on rename / success).
    needs_auto_title: HashSet<String>,
    /// Re-splice **N Files** cards as ACP history arrives (SessionOpened can
    /// race ahead of replay `Update`s on cold start).
    pending_file_change_restore: bool,
    entries: Vec<Entry>,
    /// Context chips for the next prompt (paperclip / paste / drag-drop).
    attachments: Vec<Attachment>,
    /// Parallel to `attachments`: image thumbnails (path or decoded paste).
    attachment_thumbs: Vec<Option<ImageThumb>>,
    /// Open `@` file/folder picker above the composer, if any.
    mention: Option<MentionMenu>,
    /// Open `/` slash-command picker above the composer, if any.
    slash: Option<SlashMenu>,
    /// ACP `available_commands_update` for the open session (`/compact`, …).
    available_commands: Vec<AvailableCommand>,
    scroller: Entity<MessageScrollerState>,
    input: Entity<TextareaState>,
    install_error: Option<SharedString>,
    /// Silent one-shot turn (commit / title / improve) — not shown in chat.
    silent: Option<SilentTurn>,
    /// In-flight Git Suggest jobs (job id → repo root). Concurrent, one per repo.
    commit_jobs: HashMap<u64, PathBuf>,
    /// Next id handed to `AgentConnection::silent_prompt`.
    next_silent_job: u64,
    /// ACP session modes from the last open (Ask/Code/…).
    modes: Option<SessionModeState>,
    /// ACP session config options (model selector, …).
    config_options: Option<Vec<SessionConfigOption>>,
    /// Cursor parameterized picker: Fast/Context/Effort per model id, so
    /// switching Model can paint instantly while `set_config_option` (which
    /// re-fetches the model catalog) is still in flight.
    model_param_cache: HashMap<String, Vec<SessionConfigOption>>,
    /// Last composer choices, re-applied whenever a chat opens.
    prefs: AgentPrefs,
    /// Live context-window usage for the open session (`usage_update`).
    usage: Option<ContextUsage>,
    /// Last known usage per chat id (this process only — not persisted).
    usage_by_chat: HashMap<String, ContextUsage>,
    /// Claude plan limits (5-hour session + week); `None` until fetched.
    plan_limits: Option<limits::PlanLimits>,
    /// The numbers on screen are older than the last poll (loaded from disk
    /// at startup, or the latest fetch failed) — shown dimmed.
    plan_limits_stale: bool,
    /// The last fetch was refused with HTTP 429.
    plan_limits_rate_limited: bool,
    /// Usage strip expanded in place (details capped so transcript keeps height).
    plan_usage_open: bool,
    /// Tool-run cards the user expanded, keyed by the run's first tool id.
    tool_groups_open: HashSet<String>,
    /// Agent is mid-compaction (`CompactionUpdate` InProgress).
    compacting: bool,
    /// Files written/deleted during the current turn (flushed to a summary card).
    turn_file_changes: HashMap<PathBuf, PendingFileChange>,
    /// Dirty/untracked contents at turn start — catches shell create/edit/delete.
    turn_git_baseline: Option<HashMap<PathBuf, Option<String>>>,
    _subscriptions: Vec<Subscription>,
}

/// Context fill for the open session.
///
/// `used` is `None` until the agent sends `usage_update` (Claude only emits
/// that mid-turn). We still seed `size` on open so the header is not blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ContextUsage {
    used: Option<u64>,
    size: u64,
}

/// Generate state of the Rename dialog. A title generated from the dialog is
/// only shown in its input box; the chat is renamed when the user clicks Rename.
struct RenameDialog {
    chat_id: String,
    /// A title turn started from this dialog is in flight.
    generating: bool,
    /// Finished title waiting for the dialog's next render (`set_value` needs a `Window`).
    result: Option<String>,
}

/// One-shot prompt that accumulates assistant text without chat bubbles.
enum SilentTurn {
    /// `notify`: show toasts when Generate was user-requested (not auto).
    /// `dialog`: started from the Rename dialog — fill its input, never rename.
    Title {
        chat_id: String,
        text: String,
        notify: bool,
        dialog: bool,
    },
    /// Rewrite composer draft; applied through `pending_improve` on next render.
    Improve { text: String },
}

/// Body of the Rename dialog. A view of its own so the buttons can show
/// Generate's spinner and the generated title can land in the input.
struct RenameChatView {
    id: String,
    input: Entity<InputState>,
    panel: WeakEntity<AgentPanel>,
    can_generate: bool,
    _sub: Subscription,
}

impl Render for RenameChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A finished title goes into the input; the user decides whether to save it.
        let generated = self
            .panel
            .update(cx, |panel, _| {
                panel.rename_dialog.as_mut().and_then(|d| d.result.take())
            })
            .ok()
            .flatten();
        if let Some(title) = generated {
            self.input.update(cx, |input, cx| {
                input.set_value(title, window, cx);
                input.focus(window, cx);
            });
        }
        let generating = self
            .panel
            .read_with(cx, |panel, _| {
                panel.rename_dialog.as_ref().is_some_and(|d| d.generating)
            })
            .unwrap_or(false);
        let can_generate = self.can_generate && !generating;

        let (panel_cancel, panel_gen, panel_ok) =
            (self.panel.clone(), self.panel.clone(), self.panel.clone());
        let (id_gen, id_ok) = (self.id.clone(), self.id.clone());
        let input_ok = self.input.clone();
        v_flex()
            .gap_4()
            .child(
                Input::new(&self.input)
                    .w_full()
                    .min_w(px(280.))
                    .disabled(generating),
            )
            .child(
                DialogFooter::new()
                    .gap_2()
                    .child(
                        Button::new("dialog-cancel")
                            .cursor_pointer()
                            .outline()
                            .label("Cancel")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                _ = panel_cancel
                                    .update(cx, |this, cx| this.close_rename_dialog(cx));
                            }),
                    )
                    .child(
                        Button::new("dialog-generate")
                            .when(can_generate, |b| b.cursor_pointer())
                            .outline()
                            .label(if generating {
                                "Generating…"
                            } else {
                                "Generate"
                            })
                            .tooltip("Ask the agent for a title from this chat")
                            // Kit paints the spinner only on buttons that have an icon.
                            .when(generating, |b| b.icon(LucideIcon::Loader).loading(true))
                            .disabled(!can_generate)
                            .when(can_generate, |b| {
                                b.on_click(move |_, window, cx| {
                                    let id = id_gen.clone();
                                    _ = panel_gen.update(cx, |this, cx| {
                                        this.start_dialog_title(id, window, cx);
                                    });
                                })
                            }),
                    )
                    .child(
                        Button::new("dialog-primary")
                            .when(!generating, |b| b.cursor_pointer())
                            .primary()
                            .label("Rename")
                            .disabled(generating)
                            .when(!generating, |b| {
                                b.on_click(move |_, window, cx| {
                                    let title = input_ok.read(cx).value().to_string();
                                    window.close_dialog(cx);
                                    let id = id_ok.clone();
                                    _ = panel_ok.update(cx, |this, cx| {
                                        this.close_rename_dialog(cx);
                                        this.rename_chat(&id, &title, cx);
                                    });
                                })
                            }),
                    ),
            )
    }
}

/// A user prompt waiting for the current turn to finish.
struct QueuedPrompt {
    /// First-line title / touch_chat seed (same as an immediate send).
    title: String,
    text: String,
    refs: Vec<UserRef>,
    blocks: Vec<ContentBlock>,
}

impl SilentTurn {
    fn text_mut(&mut self) -> &mut String {
        match self {
            Self::Title { text, .. } | Self::Improve { text } => text,
        }
    }
}

struct MentionMenu {
    query: MentionQuery,
    /// Cursor byte offset when the menu was last refreshed.
    cursor: usize,
    selected: usize,
    hits: Vec<MentionHit>,
    /// Keeps ↑↓ selection inside the scroll viewport.
    scroll: ScrollHandle,
}

struct SlashMenu {
    query: SlashQuery,
    cursor: usize,
    selected: usize,
    hits: Vec<AvailableCommand>,
    scroll: ScrollHandle,
}

impl EventEmitter<AgentPanelEvent> for AgentPanel {}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Compact token count for the header / history (`53K`, `1.2M`).
fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if m >= 10.0 {
            format!("{m:.0}M")
        } else {
            format!("{m:.1}M")
        }
    } else if n >= 10_000 {
        format!("{}K", (n + 500) / 1_000)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn format_context_usage(u: ContextUsage) -> String {
    let used = match u.used {
        Some(n) => format_tokens(n),
        None => "—".into(),
    };
    format!("{} / {}", used, format_tokens(u.size))
}

/// Best-effort window size from the model / Context picker (until ACP reports).
fn estimate_context_window_size(options: &Option<Vec<SessionConfigOption>>) -> u64 {
    if let Some(label) = model_family_split(options).and_then(|s| s.context_label)
        && let Some(n) = tokens_from_context_label(&label)
    {
        return n;
    }
    if let Some(ctx) = find_context_select(options) {
        let label = ctx
            .choices
            .iter()
            .find(|(id, _)| id == &ctx.current)
            .map(|(_, n)| n.as_str())
            .unwrap_or(ctx.current.as_str());
        if let Some(n) = tokens_from_context_label(label) {
            return n;
        }
    }
    if let Some(id) =
        find_select(options, Some(SessionConfigOptionCategory::Model), "model").map(|m| m.current)
        && let Some(n) = context_from_model_id(&id).and_then(|l| tokens_from_context_label(&l))
    {
        return n;
    }
    // Claude ACP's own default until the first authoritative usage_update.
    200_000
}

fn tokens_from_context_label(label: &str) -> Option<u64> {
    let l = label.trim().to_ascii_uppercase();
    if l == "1M" || l == "1.0M" {
        return Some(1_000_000);
    }
    if let Some(rest) = l.strip_suffix('M')
        && let Ok(m) = rest.parse::<f64>()
    {
        return Some((m * 1_000_000.0).round() as u64);
    }
    if let Some(rest) = l.strip_suffix('K')
        && let Ok(k) = rest.parse::<u64>()
    {
        return Some(k.saturating_mul(1_000));
    }
    None
}

/// First line of the first prompt, shortened — until the agent sends a title.
fn chat_title(prompt: &str) -> String {
    let line = prompt.lines().next().unwrap_or("").trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    if title.is_empty() {
        "Untitled chat".into()
    } else {
        title
    }
}

/// `just now` / `5m ago` / `3h ago` / `2d ago`.
fn relative_time(then: u64, now: u64) -> String {
    let secs = now.saturating_sub(then);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

impl AgentPanel {
    pub fn new(open: AgentPanelOpen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let AgentPanelOpen {
            roots,
            settings,
            chats,
            active,
            prefs,
            awaiting_pick,
        } = open;
        // Plan limits come from Claude's own login; skip for custom agents
        // and in tests (no network).
        let polls_limits = !cfg!(test) && settings.command.is_none() && !awaiting_pick;
        // Last good numbers survive a restart, so a rate-limited endpoint
        // does not blank the strip (dimmed until a fetch succeeds).
        let saved_limits = if polls_limits {
            limits::load_snapshot()
        } else {
            None
        };
        let saved_limits_stale = saved_limits.is_some();
        if polls_limits {
            cx.spawn(async move |this, cx| {
                // Undocumented OAuth usage endpoint: it 429s if polled hard
                // (or after a burst of other clients), so poll gently and
                // back off for minutes — not seconds — once refused.
                let mut retry: Option<u64> = None;
                loop {
                    let fetched = cx.background_spawn(async { limits::fetch() }).await;
                    let failure = fetched.as_ref().err().map(|e| e.rate_limited);
                    if this
                        .update(cx, |this, cx| this.apply_limits_fetch(fetched, cx))
                        .is_err()
                    {
                        break;
                    }
                    let wait = match failure {
                        None => {
                            retry = None;
                            limits::HEALTHY_POLL_SECS
                        }
                        Some(rate_limited) => {
                            let delay = limits::retry_delay(retry, rate_limited);
                            retry = Some(delay);
                            delay
                        }
                    };
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(wait))
                        .await;
                }
            })
            .detach();
        }
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask the agent… · @ files · / commands")
                .auto_grow(2, 10)
                .submit_on_enter(true)
        });
        let enter =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        if this.mention.is_some() {
                            this.confirm_mention(window, cx);
                        } else if this.slash.is_some() {
                            this.confirm_slash(window, cx);
                        } else {
                            this.send(window, cx);
                        }
                    }
                    InputEvent::Change => this.refresh_composer_menus(cx),
                    _ => {}
                },
            );
        // ponytail: Textarea eats ↑↓/Esc; intercept while @ or / menu is open.
        // Also ⌘N/Ctrl+N — Kit focus may not put parent `Agent` key context on
        // the stack, so catch New Chat here when the composer is focused.
        let panel = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(panel) = panel.upgrade() else {
                return;
            };
            panel.update(cx, |this, cx| {
                let ks = &event.keystroke;
                if ks.key.as_str() == "n"
                    && ks.modifiers.secondary()
                    && !ks.modifiers.alt
                    && !ks.modifiers.shift
                {
                    let composer_focused = this.input.read(cx).focus_handle(cx).is_focused(window);
                    if composer_focused {
                        this.new_chat(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if this.mention.is_some() {
                    match ks.key.as_str() {
                        "up" => {
                            this.mention_move(-1);
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "down" => {
                            this.mention_move(1);
                            cx.stop_propagation();
                            cx.notify();
                        }
                        // Dive into folder without attaching (Enter attaches).
                        "right" | "tab" => {
                            this.dive_mention(window, cx);
                            cx.stop_propagation();
                        }
                        "escape" => {
                            this.close_mention(cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                    return;
                }
                if this.slash.is_some() {
                    match ks.key.as_str() {
                        "up" => {
                            this.slash_move(-1);
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "down" => {
                            this.slash_move(1);
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "escape" => {
                            this.close_slash(cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }
            });
        });
        Self {
            agent_name: default_name(&settings),
            settings,
            roots,
            reconnect_after_turn: false,
            status: if awaiting_pick {
                Status::PickAgent
            } else {
                Status::Idle
            },
            info: None,
            launch: None,
            connection: None,
            pending_auth_ids: Vec::new(),
            generation: 0,
            turn_running: false,
            nested_menu_open: Rc::new(Cell::new(false)),
            outbound: VecDeque::new(),
            suspend_after_turn: false,
            chats,
            active,
            session: None,
            opening: None,
            opens_in_flight: 0,
            transcript_of: None,
            title_transcripts: HashMap::new(),
            pending_title: None,
            pending_improve: None,
            rename_dialog: None,
            needs_auto_title: HashSet::new(),
            pending_file_change_restore: false,
            entries: Vec::new(),
            attachments: Vec::new(),
            attachment_thumbs: Vec::new(),
            mention: None,
            slash: None,
            available_commands: Vec::new(),
            scroller,
            input,
            install_error: None,
            silent: None,
            commit_jobs: HashMap::new(),
            next_silent_job: 0,
            modes: None,
            config_options: None,
            model_param_cache: HashMap::new(),
            prefs,
            usage: None,
            usage_by_chat: HashMap::new(),
            plan_limits: saved_limits,
            plan_limits_stale: saved_limits_stale,
            plan_limits_rate_limited: false,
            plan_usage_open: false,
            tool_groups_open: HashSet::new(),
            compacting: false,
            turn_file_changes: HashMap::new(),
            turn_git_baseline: None,
            _subscriptions: vec![enter, keys],
        }
    }

    fn prompt_caps(&self) -> PromptCaps {
        PromptCaps {
            image: self.info.as_ref().is_some_and(|i| i.can_image),
            embedded_context: self.info.as_ref().is_some_and(|i| i.can_embedded_context),
        }
    }

    /// Add a file / selection / image chip (dedupes identical attachments).
    pub fn attach_context(&mut self, attachment: Attachment, cx: &mut Context<Self>) {
        if self.attachments.len() >= MAX_ATTACHMENTS {
            self.push_notice(
                format!("At most {MAX_ATTACHMENTS} attachments per message."),
                true,
                cx,
            );
            return;
        }
        let dup = self.attachments.iter().any(|a| a == &attachment);
        if dup {
            return;
        }
        if matches!(attachment, Attachment::Image { .. }) && !self.prompt_caps().image {
            self.push_notice("This agent does not accept images.", true, cx);
            return;
        }
        let thumb = thumb_for_attachment(&attachment);
        self.attachments.push(attachment);
        self.attachment_thumbs.push(thumb);
        cx.notify();
    }

    /// Labels of chips queued for the next prompt (tests).
    #[cfg(test)]
    pub fn attachment_labels(&self) -> Vec<String> {
        self.attachments.iter().map(Attachment::label).collect()
    }

    /// Active chat title from the index (tests).
    #[cfg(test)]
    pub fn active_chat_title(&self) -> Option<String> {
        let id = self.active.as_deref()?;
        self.chats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.title.clone())
    }

    /// Current ACP session mode id (tests).
    #[cfg(test)]
    pub fn current_mode_id(&self) -> Option<String> {
        self.modes.as_ref().map(|m| m.current_mode_id.to_string())
    }

    /// Active chat id (tests).
    #[cfg(test)]
    pub fn active_chat_id(&self) -> Option<String> {
        self.active.clone()
    }

    /// Title for a chat id (tests).
    #[cfg(test)]
    pub fn chat_title(&self, id: &str) -> Option<String> {
        self.chats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.title.clone())
    }

    /// Start a new chat from tests (same as the header Plus).
    #[cfg(test)]
    pub fn new_chat_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_chat(window, cx);
    }

    /// Current model config value id (tests).
    #[cfg(test)]
    pub fn current_model_id(&self) -> Option<String> {
        find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )
        .map(|s| s.current)
    }

    /// Parsed model family label from the Model option (tests), e.g. `Sonnet`.
    #[cfg(test)]
    pub fn current_model_family(&self) -> Option<String> {
        model_family_split(&self.config_options).map(|s| s.family)
    }

    /// Parsed version label for the current family (tests), e.g. `4.5`.
    #[cfg(test)]
    pub fn current_model_version_label(&self) -> Option<String> {
        model_family_split(&self.config_options).and_then(|s| s.version_label)
    }

    /// Context window label for the current model (tests), e.g. `1M` / `200K`.
    #[cfg(test)]
    pub fn current_model_context_label(&self) -> Option<String> {
        model_family_split(&self.config_options).and_then(|s| s.context_label)
    }

    /// Whether Fast mode is on (tests).
    #[cfg(test)]
    pub fn fast_mode_on(&self) -> Option<bool> {
        find_fast_option(&self.config_options).map(fast_is_on)
    }

    /// Built-in Claude ACP adapter (OpusPlan / plan-limits / Claude meta).
    ///
    /// FakeAgent tests never set `launch` — rely on workspace settings
    /// (`command: None` / slot `claude`). Cursor is never Claude.
    fn is_claude_agent(&self) -> bool {
        match builtin_agent(&self.settings) {
            Some(BuiltinAgent::Claude) => true,
            Some(_) => false,
            None => self.launch.as_ref().is_some_and(|l| l.claude),
        }
    }

    /// Built-in Cursor Agent — Mode ≠ approval; ACP always asks, so we
    /// auto-allow (and launch with `--force`).
    fn is_cursor_agent(&self) -> bool {
        matches!(builtin_agent(&self.settings), Some(BuiltinAgent::Cursor))
    }

    /// Whether the OpusPlan Switch is available (Claude + agent advertises the alias).
    #[cfg(test)]
    pub fn opusplan_available(&self) -> bool {
        self.is_claude_agent() && find_opusplan_choice(&self.config_options).is_some()
    }

    /// Whether OpusPlan is on — sticky prefs, not only live Model current (tests).
    #[cfg(test)]
    pub fn opusplan_on(&self) -> bool {
        self.is_claude_agent() && opusplan_is_on(&self.prefs, &self.config_options)
    }

    /// Whether Model / Version / Context pickers should render (tests).
    #[cfg(test)]
    pub fn composer_model_pickers_visible(&self) -> bool {
        self.composer_shows_model_pickers()
            && (model_family_split(&self.config_options).is_some()
                || find_select(
                    &self.config_options,
                    Some(SessionConfigOptionCategory::Model),
                    "model",
                )
                .is_some())
    }

    /// Composer Model row: hidden only while Claude OpusPlan Switch is on.
    fn composer_shows_model_pickers(&self) -> bool {
        !(self.is_claude_agent() && opusplan_is_on(&self.prefs, &self.config_options))
    }

    /// Family labels offered by the Model picker (tests) — excludes OpusPlan.
    #[cfg(test)]
    pub fn model_picker_families_for_test(&self) -> Vec<String> {
        let Some(split) = model_family_split(&self.config_options) else {
            return Vec::new();
        };
        let mut families = Vec::new();
        for c in &split.choices {
            if !families.iter().any(|f| f == &c.family) {
                families.push(c.family.clone());
            }
        }
        families
    }

    /// Simulate Claude resolving `opusplan` to a concrete Model current (tests).
    #[cfg(test)]
    pub fn simulate_resolved_model_for_test(&mut self, model_id: &str, cx: &mut Context<Self>) {
        if let Some(options) = &mut self.config_options
            && let Some(opt) = options.iter_mut().find(|o| o.id.0.as_ref() == "model")
            && let SessionConfigKind::Select(select) = &mut opt.kind
        {
            select.current_value = model_id.to_owned().into();
        }
        cx.notify();
    }

    /// Live context usage label for the open session (tests), e.g. `20K / 200K`.
    #[cfg(test)]
    pub fn context_usage_label(&self) -> Option<String> {
        self.usage.map(format_context_usage)
    }

    /// Whether Mode/Model/… row is populated (tests).
    #[cfg(test)]
    pub fn has_composer_config_for_test(&self) -> bool {
        self.has_composer_config_controls()
    }

    /// Mode choice ids shown in the composer picker (tests) — after model filtering.
    #[cfg(test)]
    pub fn mode_choice_ids(&self) -> Vec<String> {
        let model_id = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )
        .map(|m| m.current);
        if let Some(opt) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Mode),
            "mode",
        ) {
            return filter_mode_choices(&opt.choices, model_id.as_deref())
                .into_iter()
                .map(|(id, _)| id)
                .collect();
        }
        let Some(modes) = &self.modes else {
            return Vec::new();
        };
        let raw: Vec<(String, String)> = modes
            .available_modes
            .iter()
            .map(|m| (m.id.to_string(), m.name.clone()))
            .collect();
        filter_mode_choices(&raw, model_id.as_deref())
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// Set session mode from tests (same path as the composer picker).
    #[cfg(test)]
    pub fn set_mode_for_test(&mut self, mode_id: &str, cx: &mut Context<Self>) {
        self.set_mode(mode_id.to_owned(), cx);
    }

    /// Pick a model family (tests) — keeps context when possible.
    #[cfg(test)]
    pub fn set_model_family_for_test(&mut self, family: &str, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let prefer_ctx = split.context_label.clone();
        let Some(id) = split
            .choices
            .iter()
            .filter(|c| c.family == family)
            .find(|c| display_context_label(&split.choices, c).as_ref() == prefer_ctx.as_ref())
            .or_else(|| split.choices.iter().find(|c| c.family == family))
            .map(|c| c.id.clone())
        else {
            return;
        };
        self.set_config_value(split.config_id, id, cx);
    }

    /// Pick a version within the current family (tests).
    #[cfg(test)]
    pub fn set_model_version_for_test(&mut self, version: &str, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let prefer_ctx = split.context_label.clone();
        let Some(id) = split
            .choices
            .iter()
            .filter(|c| c.family == split.family && c.version.as_deref() == Some(version))
            .find(|c| c.context == prefer_ctx)
            .or_else(|| {
                split
                    .choices
                    .iter()
                    .find(|c| c.family == split.family && c.version.as_deref() == Some(version))
            })
            .map(|c| c.id.clone())
        else {
            return;
        };
        self.set_config_value(split.config_id, id, cx);
    }

    /// Pick a context window within the current family+version (tests).
    #[cfg(test)]
    pub fn set_model_context_for_test(&mut self, context: &str, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let Some(id) = context_choice_id(&split, context) else {
            return;
        };
        self.set_config_value(split.config_id, id, cx);
    }

    /// Toggle Fast mode from tests.
    #[cfg(test)]
    pub fn set_fast_mode_for_test(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_fast_mode(on, cx);
    }

    /// Toggle OpusPlan from tests.
    #[cfg(test)]
    pub fn set_opusplan_for_test(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set_opusplan_mode(on, cx);
    }

    /// Set a config option like the composer pickers do (tests) — the Mode
    /// picker goes through this path, not legacy `set_mode`.
    #[cfg(test)]
    pub fn set_config_for_test(&mut self, config_id: &str, value: &str, cx: &mut Context<Self>) {
        self.set_config_value(config_id.to_owned(), value.to_owned(), cx);
    }

    /// Feed an agent `session/update` straight into the panel (tests).
    #[cfg(test)]
    pub fn apply_update_for_test(&mut self, update: SessionUpdate, cx: &mut Context<Self>) {
        self.apply_update(update, cx);
    }

    /// `(first, last)` entry index of every collapsible tool run (tests).
    #[cfg(test)]
    pub fn tool_runs_for_test(&self) -> Vec<(usize, usize)> {
        let mut runs: Vec<_> = (0..self.entries.len())
            .filter_map(|ix| tool_run(&self.entries, ix))
            .collect();
        runs.dedup();
        runs
    }

    /// Click the card header of the run starting at `start`; returns whether it is open (tests).
    #[cfg(test)]
    pub fn toggle_tool_group_for_test(&mut self, start: usize, cx: &mut Context<Self>) -> bool {
        self.toggle_tool_group(start, cx);
        match self.entries.get(start) {
            Some(Entry::Tool(t)) => self.tool_groups_open.contains(&t.id.to_string()),
            _ => false,
        }
    }

    /// Current value of the Mode config option (tests).
    #[cfg(test)]
    pub fn mode_config_current_for_test(&self) -> Option<String> {
        find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Mode),
            "mode",
        )
        .map(|s| s.current)
    }

    /// Whether Mode / Model / Fast / OpusPlan controls are locked (tests).
    #[cfg(test)]
    pub fn config_controls_locked_for_test(&self) -> bool {
        self.config_controls_locked()
    }

    /// Model remembered for the OpusPlan Switch to restore (tests).
    #[cfg(test)]
    pub fn model_before_opusplan_for_test(&self) -> Option<String> {
        self.prefs.model_before_opusplan.clone()
    }

    /// Clone of the agent's config options (tests) — for fake `ConfigOptionUpdate`.
    #[cfg(test)]
    pub fn config_options_for_test(&self) -> Vec<SessionConfigOption> {
        self.config_options.clone().unwrap_or_default()
    }

    /// Plain composer draft text (tests).
    #[cfg(test)]
    pub fn composer_text_for_test(&self, cx: &App) -> String {
        self.input.read(cx).content().text().to_string()
    }

    /// Seed sticky prefs as if loaded from disk (tests).
    #[cfg(test)]
    pub fn seed_prefs_for_test(&mut self, prefs: AgentPrefs) {
        self.prefs = prefs;
    }

    /// Labels currently shown in the `@` mention menu (tests).
    #[cfg(test)]
    pub fn mention_labels(&self) -> Vec<String> {
        self.mention
            .as_ref()
            .map(|m| m.hits.iter().map(|h| h.label.clone()).collect())
            .unwrap_or_default()
    }

    /// Set composer text and refresh `@` mentions (tests — `set_value` alone
    /// does not emit `InputEvent::Change`).
    #[cfg(test)]
    pub fn set_composer_text_for_test(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let caret = text.len();
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_selected_range(caret..caret, cx);
        });
        self.refresh_mention(cx);
    }

    /// Confirm the selected `@` mention into the composer (tests).
    #[cfg(test)]
    pub fn confirm_mention_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_mention(window, cx);
    }

    /// Workspace roots the agent was given; the first is its cwd (tests).
    #[cfg(test)]
    pub fn roots_for_test(&self) -> &[PathBuf] {
        &self.roots
    }

    /// `(name, offset in bubble text)` of the last user bubble's refs (tests).
    #[cfg(test)]
    pub fn last_user_refs_for_test(&self) -> Vec<(String, Option<usize>)> {
        self.entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::User { refs, .. } => {
                    Some(refs.iter().map(|r| (r.name.to_string(), r.at)).collect())
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Labels of inline `@` tokens in the composer (tests).
    #[cfg(test)]
    pub fn prompt_mention_names_for_test(&self, cx: &App) -> Vec<String> {
        self.input
            .read(cx)
            .tokens()
            .iter()
            .map(|s| s.token().label().to_string())
            .collect()
    }

    pub fn remove_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
            if index < self.attachment_thumbs.len() {
                self.attachment_thumbs.remove(index);
            }
            cx.notify();
        }
    }

    fn refresh_composer_menus(&mut self, cx: &mut Context<Self>) {
        self.refresh_mention(cx);
        if self.mention.is_some() {
            if self.slash.take().is_some() {
                cx.notify();
            }
            return;
        }
        self.refresh_slash(cx);
    }

    fn refresh_mention(&mut self, cx: &mut Context<Self>) {
        let (text, cursor, token_ranges) = self.input.read_with(cx, |input, _| {
            (
                input.value().to_string(),
                input.selected_range().end,
                input.tokens().iter().map(|s| s.range()).collect::<Vec<_>>(),
            )
        });
        let Some(query) = mention::mention_at_cursor(&text, cursor) else {
            if self.mention.take().is_some() {
                cx.notify();
            }
            return;
        };
        // Ignore `@` that is only the backing text of an existing inline token.
        if token_ranges
            .iter()
            .any(|r| r.start <= query.at && query.at < r.end)
        {
            if self.mention.take().is_some() {
                cx.notify();
            }
            return;
        }
        let hits = mention::list_mentions(&self.roots, &query.query, MAX_MENTION_HITS);
        let selected = self
            .mention
            .as_ref()
            .filter(|m| m.query.query == query.query)
            .map(|m| m.selected.min(hits.len().saturating_sub(1)))
            .unwrap_or(0);
        let scroll = self
            .mention
            .as_ref()
            .filter(|m| m.query.query == query.query)
            .map(|m| m.scroll.clone())
            .unwrap_or_default();
        self.mention = Some(MentionMenu {
            query,
            cursor,
            selected,
            hits,
            scroll: scroll.clone(),
        });
        scroll.scroll_to_item(selected);
        cx.notify();
    }

    fn refresh_slash(&mut self, cx: &mut Context<Self>) {
        if self.available_commands.is_empty() {
            if self.slash.take().is_some() {
                cx.notify();
            }
            return;
        }
        let (text, cursor) = self.input.read_with(cx, |input, _| {
            (input.value().to_string(), input.selected_range().end)
        });
        let Some(query) = slash::slash_at_cursor(&text, cursor) else {
            if self.slash.take().is_some() {
                cx.notify();
            }
            return;
        };
        let hits: Vec<AvailableCommand> = slash::filter_commands(
            &self.available_commands,
            &query.query,
            MAX_SLASH_HITS,
            |c| c.name.as_str(),
            |c| c.description.as_str(),
        )
        .into_iter()
        .cloned()
        .collect();
        let selected = self
            .slash
            .as_ref()
            .filter(|m| m.query.query == query.query)
            .map(|m| m.selected.min(hits.len().saturating_sub(1)))
            .unwrap_or(0);
        let scroll = self
            .slash
            .as_ref()
            .filter(|m| m.query.query == query.query)
            .map(|m| m.scroll.clone())
            .unwrap_or_default();
        self.slash = Some(SlashMenu {
            query,
            cursor,
            selected,
            hits,
            scroll: scroll.clone(),
        });
        scroll.scroll_to_item(selected);
        cx.notify();
    }

    fn close_mention(&mut self, cx: &mut Context<Self>) {
        if self.mention.take().is_some() {
            cx.notify();
        }
    }

    fn close_slash(&mut self, cx: &mut Context<Self>) {
        if self.slash.take().is_some() {
            cx.notify();
        }
    }

    fn mention_move(&mut self, delta: isize) {
        let Some(menu) = self.mention.as_mut() else {
            return;
        };
        if menu.hits.is_empty() {
            return;
        }
        let n = menu.hits.len() as isize;
        let next = (menu.selected as isize + delta).rem_euclid(n) as usize;
        menu.selected = next;
        menu.scroll.scroll_to_item(next);
    }

    fn slash_move(&mut self, delta: isize) {
        let Some(menu) = self.slash.as_mut() else {
            return;
        };
        if menu.hits.is_empty() {
            return;
        }
        let n = menu.hits.len() as isize;
        let next = (menu.selected as isize + delta).rem_euclid(n) as usize;
        menu.selected = next;
        menu.scroll.scroll_to_item(next);
    }

    fn confirm_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.mention.as_ref() else {
            return;
        };
        let Some(hit) = menu.hits.get(menu.selected).cloned() else {
            self.close_mention(cx);
            return;
        };
        let at = menu.query.at;
        let cursor = menu.cursor;
        let token_count = self.input.read(cx).tokens().len();
        if token_count >= MAX_ATTACHMENTS {
            self.push_notice(
                format!("At most {MAX_ATTACHMENTS} @ mentions per message."),
                true,
                cx,
            );
            self.close_mention(cx);
            return;
        }
        let mut name = hit
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| hit.path.display().to_string());
        if hit.is_dir && !name.ends_with('/') {
            name.push('/');
        }
        // Backing text is the basename (no leading `@` — that would re-trigger the
        // mention menu). Rendered as an inline chip inside the prompt Textarea.
        let token =
            InlineToken::new(hit.path.to_string_lossy().to_string(), name.clone()).with_label(name);
        self.mention = None;
        let result = self.input.update(cx, |input, cx| {
            input.replace_range_with_token(at..cursor, token, window, cx)
        });
        if let Err(err) = result {
            log::warn!("agent: insert @ token failed: {err}");
            self.push_notice("Could not insert that mention.", true, cx);
        }
        cx.notify();
    }

    /// Browse into the selected folder (`→` / Tab); does not attach.
    fn dive_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.mention.as_ref() else {
            return;
        };
        let Some(hit) = menu.hits.get(menu.selected).filter(|h| h.is_dir).cloned() else {
            return;
        };
        let at = menu.query.at;
        let cursor = menu.cursor;
        let text = self
            .input
            .read_with(cx, |input, _| input.value().to_string());
        let rel = mention::mention_rel_label(&self.roots, &hit.path);
        let insert = format!("@{}/", rel.trim_end_matches('/'));
        let (out, caret) = mention::replace_mention(&text, at, cursor, &insert);
        self.input.update(cx, |input, cx| {
            input.set_value(&out, window, cx);
            input.set_selected_range(caret..caret, cx);
        });
        self.refresh_mention(cx);
    }

    fn pick_mention(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.mention.as_mut() {
            menu.selected = index;
        }
        // Same as Enter: insert `@path` into the prompt. Dive with →/Tab only.
        self.confirm_mention(window, cx);
    }

    fn confirm_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.slash.as_ref() else {
            return;
        };
        let Some(cmd) = menu.hits.get(menu.selected).cloned() else {
            self.close_slash(cx);
            return;
        };
        let at = menu.query.at;
        let cursor = menu.cursor;
        let name = cmd.name.trim_start_matches('/');
        // Trailing space when the command takes free-text input (hint shown by agent).
        let insert = if cmd.input.is_some() {
            format!("/{name} ")
        } else {
            format!("/{name}")
        };
        let text = self
            .input
            .read_with(cx, |input, _| input.value().to_string());
        let (out, caret) = slash::replace_slash(&text, at, cursor, &insert);
        self.slash = None;
        self.input.update(cx, |input, cx| {
            input.set_value(&out, window, cx);
            input.set_selected_range(caret..caret, cx);
        });
        cx.notify();
    }

    fn pick_slash(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.slash.as_mut() {
            menu.selected = index;
        }
        self.confirm_slash(window, cx);
    }

    pub fn chats(&self) -> &[AgentChat] {
        &self.chats
    }

    pub fn prefs(&self) -> &AgentPrefs {
        &self.prefs
    }

    pub fn settings(&self) -> &AgentSettings {
        &self.settings
    }

    /// Replace launch / silent-model settings (e.g. after another panel saved).
    pub fn set_settings(&mut self, settings: AgentSettings, cx: &mut Context<Self>) {
        if self.settings == settings {
            return;
        }
        self.settings = settings;
        self.agent_name = default_name(&self.settings);
        cx.notify();
    }

    /// Sync global silent / subagent model without changing which agent this panel launches.
    pub fn set_shared_agent_models(
        &mut self,
        silent_model: Option<String>,
        subagent_model: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let silent = silent_model.filter(|s| !s.is_empty());
        let sub = subagent_model.filter(|s| !s.is_empty());
        if self.settings.silent_model == silent && self.settings.subagent_model == sub {
            return;
        }
        self.settings.silent_model = silent;
        self.settings.subagent_model = sub;
        cx.notify();
    }

    /// Global utility model for silent jobs (`None` = inherit chat model).
    pub fn set_silent_model(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let next = id.filter(|s| !s.is_empty());
        if self.settings.silent_model == next {
            return;
        }
        self.settings.silent_model = next;
        cx.emit(AgentPanelEvent::SettingsChanged);
        cx.notify();
    }

    /// Default Claude Code subagent model (`CLAUDE_CODE_SUBAGENT_MODEL`).
    /// Takes effect the next time the agent process starts; never restarts the chat.
    pub fn set_subagent_model(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let next = id.filter(|s| !s.is_empty());
        if self.settings.subagent_model == next {
            return;
        }
        self.settings.subagent_model = next;
        cx.emit(AgentPanelEvent::SettingsChanged);
        cx.notify();
    }

    fn set_subagent_model_family(&mut self, family: String, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let prefer_version = self
            .settings
            .subagent_model
            .as_deref()
            .and_then(|id| split.choices.iter().find(|c| c.id == id))
            .and_then(|c| c.version.clone());
        let id = pick_silent_model_id(&split.choices, &family, prefer_version.as_deref(), None)
            .or_else(|| pick_silent_model_id(&split.choices, &family, None, None));
        self.set_subagent_model(id, cx);
    }

    fn set_subagent_model_version(&mut self, version: String, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let Some(family) = self
            .settings
            .subagent_model
            .as_deref()
            .and_then(|id| split.choices.iter().find(|c| c.id == id))
            .map(|c| c.family.clone())
        else {
            return;
        };
        let id = pick_silent_model_id(
            &split.choices,
            &family,
            Some(&version),
            self.settings.subagent_model.as_deref(),
        );
        self.set_subagent_model(id, cx);
    }

    /// Pick a utility-model family (keeps version/context when possible).
    fn set_silent_model_family(&mut self, family: String, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let current = self
            .settings
            .silent_model
            .as_ref()
            .and_then(|id| split.choices.iter().find(|c| &c.id == id));
        let prefer_ver = current.and_then(|c| c.version.clone());
        let prefer_ctx = current.and_then(|c| display_context_label(&split.choices, c));
        let id = pick_silent_model_id(
            &split.choices,
            &family,
            prefer_ver.as_deref(),
            prefer_ctx.as_deref(),
        )
        .or_else(|| pick_silent_model_id(&split.choices, &family, None, None));
        self.set_silent_model(id, cx);
    }

    /// Pick a utility-model version within the current silent family.
    fn set_silent_model_version(&mut self, version: String, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let current = self
            .settings
            .silent_model
            .as_ref()
            .and_then(|id| split.choices.iter().find(|c| &c.id == id));
        let family = current
            .map(|c| c.family.clone())
            .unwrap_or_else(|| split.family.clone());
        let prefer_ctx = current.and_then(|c| display_context_label(&split.choices, c));
        let id = pick_silent_model_id(
            &split.choices,
            &family,
            Some(&version),
            prefer_ctx.as_deref(),
        );
        self.set_silent_model(id, cx);
    }

    /// Pick a utility-model context within the current silent family+version.
    fn set_silent_model_context(&mut self, context: String, cx: &mut Context<Self>) {
        let Some(split) = model_family_split(&self.config_options) else {
            return;
        };
        let current = self
            .settings
            .silent_model
            .as_ref()
            .and_then(|id| split.choices.iter().find(|c| &c.id == id));
        let family = current
            .map(|c| c.family.clone())
            .unwrap_or_else(|| split.family.clone());
        let version = current.and_then(|c| c.version.clone());
        let id = pick_silent_model_id(
            &split.choices,
            &family,
            version.as_deref(),
            Some(context.as_str()),
        );
        self.set_silent_model(id, cx);
    }

    /// Active chat, only once it is in the index (a never-prompted new chat
    /// is not worth reopening).
    pub fn active_chat(&self) -> Option<&str> {
        self.active
            .as_deref()
            .filter(|id| self.chats.iter().any(|c| c.id == *id))
    }

    /// Connect (or reconnect after a suspend) if nothing is running.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        self.suspend_after_turn = false;
        if matches!(self.status, Status::Idle | Status::Suspended) {
            self.start(cx);
        }
    }

    /// Folders were added to / removed from this workspace. A live agent
    /// reconnects (resuming the chat) so it sees the new set of roots.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        if roots == self.roots {
            return;
        }
        self.roots = roots;
        if self.turn_running || self.silent.is_some() {
            self.reconnect_after_turn = true;
        } else if self.connection.is_some() {
            self.start(cx);
        }
    }

    /// The workspace went to the background. A running turn keeps going; the
    /// agent stops once idle. The transcript stays for a later resume.
    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        if self.turn_running || self.silent.is_some() {
            self.suspend_after_turn = true;
        } else if self.connection.is_some() {
            self.disconnect(cx);
            self.status = Status::Suspended;
            cx.notify();
        }
    }

    /// `"you: …"` / `"agent: …"` lines of the transcript (tests).
    #[cfg(test)]
    pub fn transcript(&self, cx: &App) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::User { text, refs } => {
                    let mut line = text.to_string();
                    for r in refs {
                        if !line.is_empty() {
                            line.push(' ');
                        }
                        line.push_str(&r.name);
                    }
                    Some(format!("you: {line}"))
                }
                Entry::Agent(state) => Some(format!(
                    "agent: {}",
                    state.read(cx).rendered_text().source()
                )),
                _ => None,
            })
            .collect()
    }

    /// Flush pending write/delete rows into a summary card (tests).
    #[cfg(test)]
    pub fn flush_file_changes_for_test(&mut self, cx: &mut Context<Self>) {
        self.flush_turn_file_changes(cx);
    }

    /// Snapshot dirty worktree like a real user turn start (tests).
    #[cfg(test)]
    pub fn begin_turn_file_tracking_for_test(&mut self) {
        self.begin_turn_file_tracking();
    }

    /// Simulate Edit tool pending → disk change → completed (tests).
    #[cfg(test)]
    pub fn note_edit_tool_for_test(
        &mut self,
        path: &Path,
        status: ToolCallStatus,
        cx: &mut Context<Self>,
    ) {
        self.track_tool_file_change(ToolKind::Edit, status, Some(path), cx);
    }

    /// Last file-change summary rows: `(basename, added, removed, deleted)`.
    #[cfg(test)]
    pub fn file_change_summaries_for_test(&self) -> Vec<(String, u32, u32, bool)> {
        self.entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                Entry::FileChanges { files, .. } => Some(
                    files
                        .iter()
                        .map(|f| {
                            let name = f
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| f.path.display().to_string());
                            (name, f.added, f.removed, f.deleted)
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// How many **N Files** cards are in the transcript (tests).
    #[cfg(test)]
    pub fn file_change_card_count_for_test(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e, Entry::FileChanges { .. }))
            .count()
    }

    /// Re-run restore after a simulated `session/load` (tests).
    #[cfg(test)]
    pub fn restore_file_change_cards_for_test(&mut self, cx: &mut Context<Self>) {
        self.restore_file_change_cards(cx);
    }

    /// `(entries, rows the transcript list knows about)` — must stay equal.
    #[cfg(test)]
    pub fn row_counts_for_test(&self, cx: &App) -> (usize, usize) {
        (self.entries.len(), self.scroller.read(cx).item_count())
    }

    /// Drop transcript UI only (tests) — stored chat cards stay in `chats`.
    #[cfg(test)]
    pub fn clear_entries_for_test(&mut self, cx: &mut Context<Self>) {
        self.clear_entries(cx);
    }

    /// Bind a chat id so flush can persist **N Files** cards (tests).
    #[cfg(test)]
    pub fn seed_chat_session_for_test(&mut self, id: &str) {
        self.session = Some(id.to_owned());
        self.transcript_of = Some(id.to_owned());
        self.active = Some(id.to_owned());
        if !self.chats.iter().any(|c| c.id == id) {
            self.chats.push(AgentChat {
                id: id.to_owned(),
                title: "Test".into(),
                ..Default::default()
            });
        }
    }

    /// Push a bare user bubble so restore can place cards by turn (tests).
    #[cfg(test)]
    pub fn push_user_for_test(&mut self, text: &str, cx: &mut Context<Self>) {
        self.push_entry(
            Entry::User {
                text: text.into(),
                refs: Vec::new(),
            },
            cx,
        );
    }

    /// Background-idle with its agent stopped (tests).
    #[cfg(test)]
    pub fn is_suspended(&self) -> bool {
        matches!(self.status, Status::Suspended) && self.connection.is_none()
    }

    /// Connected chat idle — user Send / queue (independent of silent jobs).
    pub fn can_prompt(&self) -> bool {
        matches!(self.status, Status::Ready)
            && !self.turn_running
            && self.connection.is_some()
            && self.session.is_some()
    }

    /// Agent can run a throwaway silent job (Improve / title / Git Suggest).
    ///
    /// Silent turns open their own ACP session (open chat `session_id`
    /// untouched), so they run beside a user turn. Requires Ready + no
    /// in-flight silent.
    pub fn can_silent_prompt(&self) -> bool {
        matches!(self.status, Status::Ready) && self.connection.is_some() && self.silent.is_none()
    }

    /// Git Suggest can start: Ready (a running user turn does not matter).
    /// Unlike [`Self::can_silent_prompt`], other Suggest jobs (other repos) do
    /// not block.
    pub fn can_suggest_commit(&self) -> bool {
        matches!(self.status, Status::Ready) && self.connection.is_some()
    }

    /// Fold a poll result into the usage strip. A failure keeps the last
    /// numbers (dimmed); an empty payload does not count as fresh.
    fn apply_limits_fetch(
        &mut self,
        fetched: Result<limits::PlanLimits, limits::FetchError>,
        cx: &mut Context<Self>,
    ) {
        match fetched {
            Ok(l) => {
                let fresh = !l.is_empty();
                let next = limits::merge(self.plan_limits.clone(), l);
                if fresh {
                    self.plan_limits_stale = false;
                }
                self.plan_limits_rate_limited = false;
                if self.plan_limits != next {
                    if let Some(next) = &next {
                        limits::save_snapshot(next);
                    }
                    self.plan_limits = next;
                }
            }
            Err(err) => {
                log::debug!("agent plan limits: {err}");
                self.plan_limits_stale = self.plan_limits.is_some();
                self.plan_limits_rate_limited = err.rate_limited;
            }
        }
        cx.notify();
    }

    /// `(has numbers, dimmed as stale, last fetch rate-limited)` (tests).
    #[cfg(test)]
    pub fn plan_limits_state_for_test(&self) -> (bool, bool, bool) {
        (
            self.plan_limits.is_some(),
            self.plan_limits_stale,
            self.plan_limits_rate_limited,
        )
    }

    /// Feed a poll result as if the background fetch returned it (tests).
    #[cfg(test)]
    pub fn apply_limits_fetch_for_test(
        &mut self,
        fetched: Result<limits::PlanLimits, limits::FetchError>,
        cx: &mut Context<Self>,
    ) {
        self.apply_limits_fetch(fetched, cx);
    }

    fn emit_promptability_changed(&self, cx: &mut Context<Self>) {
        cx.emit(AgentPanelEvent::PromptabilityChanged);
    }

    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.can_prompt()
    }

    /// Whether a prompt turn is in flight (quitting would cut it off).
    pub fn is_turn_running(&self) -> bool {
        self.turn_running
    }

    /// Whether Improve prompt is rewriting the composer (tests).
    #[cfg(test)]
    pub fn is_improving_for_test(&self) -> bool {
        matches!(self.silent, Some(SilentTurn::Improve { .. }))
    }

    /// No silent job (Improve / title / Suggest) is in flight (tests).
    #[cfg(test)]
    pub fn silent_idle_for_test(&self) -> bool {
        self.silent.is_none()
    }

    /// Start Improve from tests (same path as the composer button).
    #[cfg(test)]
    pub fn request_improve_for_test(&mut self, cx: &mut Context<Self>) -> bool {
        self.request_improve_prompt(cx)
    }

    /// Seed a tool row with Allow/Reject pending permission (tests).
    #[cfg(test)]
    pub fn inject_pending_permission_for_test(
        &mut self,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<Option<PermissionOptionId>> {
        let (tx, rx) = flume::bounded(1);
        self.ask_permission(
            PermissionAsk {
                tool_call: ToolCallUpdate::new(
                    "t-perm",
                    ToolCallUpdateFields::new().title("Edit notes.txt"),
                ),
                options: vec![
                    PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce),
                    PermissionOption::new("reject", "Reject", PermissionOptionKind::RejectOnce),
                ],
                reply: tx,
            },
            cx,
        );
        rx
    }

    /// Seed a Cursor `create_plan` card awaiting Build / Reject (tests).
    #[cfg(test)]
    pub fn inject_create_plan_for_test(
        &mut self,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<CursorCreatePlanOutcome> {
        let (tx, rx) = flume::bounded(1);
        self.push_create_plan(
            CreatePlanAsk {
                tool_call_id: "plan-1".into(),
                name: Some("Refactor tabs".into()),
                overview: Some("Tighten layout".into()),
                plan: "1. Inspect sizing.\n2. Update calculations.".into(),
                todos: Vec::new(),
                reply: tx,
            },
            cx,
        );
        rx
    }

    /// True when the create_plan card for `plan-1` still awaits Build (tests).
    #[cfg(test)]
    pub fn has_pending_create_plan_for_test(&self) -> bool {
        self.entries.iter().any(|e| {
            matches!(
                e,
                Entry::CursorPlan(p) if p.tool_call_id == "plan-1" && p.reply.is_some()
            )
        })
    }

    /// Pretend a user turn is open (tests — create_plan is mid-turn when Build fires).
    #[cfg(test)]
    pub fn set_turn_running_for_test(&mut self, running: bool) {
        self.turn_running = running;
    }

    /// Answer the pending permission on tool `t-perm` (tests).
    #[cfg(test)]
    pub fn answer_permission_for_test(&mut self, option_id: &str, cx: &mut Context<Self>) {
        self.answer_permission(
            &ToolCallId::new("t-perm"),
            PermissionOptionId::new(option_id.to_owned()),
            cx,
        );
    }

    /// True when tool `t-perm` still has a pending permission (tests).
    #[cfg(test)]
    pub fn has_pending_permission_for_test(&self) -> bool {
        let id = ToolCallId::new("t-perm");
        self.tool_index(&id)
            .is_some_and(|ix| matches!(&self.entries[ix], Entry::Tool(t) if t.permission.is_some()))
    }

    /// Delete a chat from tests (same path as the confirm dialog).
    #[cfg(test)]
    pub fn delete_chat_for_test(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_chat(id.to_owned(), window, cx);
    }

    /// Force the Install empty-state (tests; does not run npm).
    #[cfg(test)]
    pub fn force_not_installed_for_test(&mut self, cx: &mut Context<Self>) {
        self.status = Status::NotInstalled;
        self.install_error = None;
        cx.notify();
    }

    /// Force Ready chrome without a live agent (tests — header logo / switch).
    #[cfg(test)]
    pub fn force_ready_chrome_for_test(&mut self, cx: &mut Context<Self>) {
        self.status = Status::Ready;
        cx.notify();
    }

    /// Force the Login empty-state (tests; does not open a terminal).
    #[cfg(test)]
    pub fn force_login_required_for_test(&mut self, cx: &mut Context<Self>) {
        self.status = Status::LoginRequired(vec![LoginMethod {
            name: "Claude.ai".into(),
            description: Some("Sign in with Claude.ai".into()),
            args: vec!["--cli".into(), "auth".into(), "login".into()],
            env: std::collections::HashMap::new(),
            replace_args: false,
            method_id: None,
        }]);
        cx.notify();
    }

    /// Current Mode + config picks for a throwaway silent session.
    fn silent_session_prefs(&self) -> (Option<String>, Vec<(String, SilentConfigValue)>) {
        let mode = self
            .modes
            .as_ref()
            .map(|m| m.current_mode_id.0.to_string())
            .or_else(|| self.prefs.mode.clone());
        let mut configs = Vec::new();
        if let Some(options) = &self.config_options {
            for opt in options {
                let id = opt.id.to_string();
                match &opt.kind {
                    SessionConfigKind::Boolean(b) => {
                        configs.push((id, SilentConfigValue::Bool(b.current_value)));
                    }
                    SessionConfigKind::Select(select) => {
                        configs.push((
                            id,
                            SilentConfigValue::Select(select.current_value.to_string()),
                        ));
                    }
                    _ => {}
                }
            }
        }
        let model = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        );
        apply_silent_model_override(
            &mut configs,
            model.as_ref(),
            self.settings.silent_model.as_deref(),
        );
        (mode, configs)
    }

    fn start_silent(&mut self, prompt: String, kind: SilentTurn, cx: &mut Context<Self>) -> bool {
        if !self.can_silent_prompt() {
            return false;
        }
        let Some(connection) = &self.connection else {
            return false;
        };
        let (mode, configs) = self.silent_session_prefs();
        let job = self.next_silent_job;
        self.next_silent_job += 1;
        connection.silent_prompt(
            job,
            vec![ContentBlock::Text(TextContent::new(prompt))],
            mode,
            configs,
        );
        // Do not set `turn_running` — that is the open chat's turn. Silent
        // uses a throwaway session; the open transcript must stay idle. A
        // running user turn keeps its file tracking.
        if !self.turn_running {
            self.turn_file_changes.clear();
            self.turn_git_baseline = None;
        }
        self.silent = Some(kind);
        self.emit_promptability_changed(cx);
        cx.notify();
        true
    }

    /// One-shot commit-message turn (any ACP agent). Does not add chat bubbles.
    ///
    /// Returns `false` if a silent job cannot start ([`Self::can_silent_prompt`]).
    pub fn request_commit_message(
        &mut self,
        root: PathBuf,
        prompt: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_suggest_commit() || self.commit_jobs.values().any(|r| *r == root) {
            return false;
        }
        let Some(connection) = &self.connection else {
            return false;
        };
        let (mode, configs) = self.silent_session_prefs();
        let job = self.next_silent_job;
        self.next_silent_job += 1;
        connection.silent_prompt(
            job,
            vec![ContentBlock::Text(TextContent::new(prompt))],
            mode,
            configs,
        );
        self.commit_jobs.insert(job, root);
        cx.notify();
        true
    }

    /// Resolve one Git Suggest job (`text` is scrubbed on success).
    fn finish_commit_job(&mut self, job: u64, ok: bool, text: &str, cx: &mut Context<Self>) {
        let Some(root) = self.commit_jobs.remove(&job) else {
            return;
        };
        let message = if ok {
            crate::git::scrub_commit_message(text)
        } else {
            String::new()
        };
        if message.is_empty() {
            cx.emit(AgentPanelEvent::CommitSuggestFailed { root });
        } else {
            cx.emit(AgentPanelEvent::CommitSuggestReady { root, message });
        }
    }

    fn fail_commit_jobs(&mut self, cx: &mut Context<Self>) {
        let jobs: Vec<u64> = self.commit_jobs.keys().copied().collect();
        for job in jobs {
            self.finish_commit_job(job, false, "", cx);
        }
    }

    /// Whether Rename → Generate can run for `chat_id` (live, cached, or loadable).
    fn can_generate_title(&self, chat_id: &str, cx: &App) -> bool {
        if self.silent.is_some() {
            return false;
        }
        if !matches!(self.status, Status::Ready) || self.connection.is_none() {
            return false;
        }
        // Text in hand: a silent turn runs beside a user turn.
        if self.title_source(chat_id, cx).is_some() {
            return true;
        }
        // Not opened this session — Generate will load it first, which
        // switches chats and so needs an idle panel.
        !self.turn_running
            && self.info.as_ref().is_some_and(|i| i.can_load)
            && self.chats.iter().any(|c| c.id == chat_id)
    }

    /// Live transcript if this chat is on screen, else a cached copy.
    fn title_source(&self, chat_id: &str, cx: &App) -> Option<String> {
        if self.active.as_deref() == Some(chat_id) {
            let live = self.transcript_for_title(cx);
            if !live.is_empty() {
                return Some(live);
            }
        }
        self.title_transcripts
            .get(chat_id)
            .filter(|t| !t.is_empty())
            .cloned()
    }

    /// One-shot chat-title turn. Uses the open transcript or a cached one.
    /// Returns `false` if busy / no text (caller may load then retry via
    /// [`Self::begin_chat_title`]).
    pub fn request_chat_title(&mut self, chat_id: String, cx: &mut Context<Self>) -> bool {
        self.request_chat_title_inner(chat_id, true, cx)
    }

    fn request_chat_title_inner(
        &mut self,
        chat_id: String,
        notify: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(transcript) = self.title_source(&chat_id, cx) else {
            return false;
        };
        self.title_transcripts
            .insert(chat_id.clone(), transcript.clone());
        self.needs_auto_title.remove(&chat_id);
        let dialog = self
            .rename_dialog
            .as_ref()
            .is_some_and(|d| d.generating && d.chat_id == chat_id);
        self.start_silent(
            build_chat_title_prompt(&transcript),
            SilentTurn::Title {
                chat_id,
                text: String::new(),
                notify,
                dialog,
            },
            cx,
        )
    }

    /// After the first real turn on a new chat, replace the first-line
    /// placeholder with an AI title (Claude sends no `session_info_update`).
    fn maybe_auto_title_after_turn(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else {
            return;
        };
        if !self.needs_auto_title.contains(&id) {
            return;
        }
        let _ = self.request_chat_title_inner(id, false, cx);
    }

    /// Generate a title for any chat: silent turn if we have text, else load
    /// that chat and generate when the replay lands.
    fn begin_chat_title(
        &mut self,
        chat_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.request_chat_title(chat_id.clone(), cx) {
            return true;
        }
        if self.turn_running || self.silent.is_some() {
            return false;
        }
        if !matches!(self.status, Status::Ready) || self.connection.is_none() {
            return false;
        }
        if !self.info.as_ref().is_some_and(|i| i.can_load) {
            return false;
        }
        if self.chats.iter().all(|c| c.id != chat_id) {
            return false;
        }
        self.pending_title = Some(chat_id.clone());
        if self.active.as_deref() == Some(chat_id.as_str()) {
            // Already active but empty — nothing to title.
            self.pending_title = None;
            return false;
        }
        self.switch_chat(chat_id, window, cx);
        true
    }

    fn cache_active_transcript(&mut self, cx: &App) {
        let Some(id) = self.transcript_of.clone().or_else(|| self.active.clone()) else {
            return;
        };
        let text = self.transcript_for_title(cx);
        if !text.is_empty() {
            self.title_transcripts.insert(id, text);
        }
    }

    fn maybe_start_pending_title(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_title.clone() else {
            return;
        };
        if self.active.as_deref() != Some(id.as_str()) {
            return;
        }
        if !self.can_silent_prompt() {
            return;
        }
        if self.transcript_for_title(cx).is_empty() {
            return;
        }
        self.pending_title = None;
        let _ = self.request_chat_title(id, cx);
    }

    fn transcript_for_title(&self, cx: &App) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            let line = match entry {
                Entry::User { text, .. } => format!("User: {text}"),
                Entry::Agent(state) => {
                    format!("Assistant: {}", state.read(cx).rendered_text().source())
                }
                _ => continue,
            };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&line);
            if out.chars().count() > 6_000 {
                break;
            }
        }
        out
    }

    fn finish_silent(&mut self, ok: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.silent.take() else {
            return;
        };
        match pending {
            SilentTurn::Title {
                chat_id,
                text,
                notify,
                dialog: true,
            } => {
                let title = if ok {
                    scrub_chat_title(&text)
                } else {
                    String::new()
                };
                // Closing the dialog clears `rename_dialog`: then say nothing.
                if let Some(dialog) = self.rename_dialog.as_mut().filter(|d| d.chat_id == chat_id) {
                    dialog.generating = false;
                    if !title.is_empty() {
                        dialog.result = Some(title);
                    } else if notify {
                        let notice = if ok {
                            "Could not generate a title."
                        } else {
                            "Title generation stopped."
                        };
                        self.push_notice(notice, ok, cx);
                    }
                }
                cx.notify();
            }
            SilentTurn::Title {
                chat_id,
                text,
                notify,
                dialog: false,
            } => {
                if ok {
                    let title = scrub_chat_title(&text);
                    if !title.is_empty() {
                        self.rename_chat(&chat_id, &title, cx);
                    } else if notify {
                        self.push_notice("Could not generate a title.", true, cx);
                    }
                } else if notify {
                    self.push_notice("Title generation stopped.", false, cx);
                }
            }
            SilentTurn::Improve { text } => {
                if ok {
                    let improved = scrub_improved_prompt(&text);
                    if improved.is_empty() {
                        self.push_notice("Could not improve the prompt.", true, cx);
                    } else {
                        self.pending_improve = Some(improved);
                    }
                } else {
                    self.push_notice("Prompt improve stopped.", false, cx);
                }
            }
        }
    }

    /// Apply a finished Improve rewrite (needs `Window` for Textarea `set_value`).
    ///
    /// Paperclip chips live outside the Textarea and are untouched. Inline `@`
    /// tokens are snapshotted before `set_value` and spliced back in front of
    /// the rewritten prose (Improve only rewrites plain text).
    fn flush_pending_improve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.pending_improve.take() else {
            return;
        };
        self.mention = None;
        self.slash = None;
        let tokens: Vec<InlineToken> = self
            .input
            .read(cx)
            .tokens()
            .iter()
            .map(|s| s.token().clone())
            .collect();
        let content = improved_composer_content(&text, &tokens);
        let caret = content.text().len();
        self.input.update(cx, |input, cx| {
            input.set_value(content, window, cx);
            input.set_selected_range(caret..caret, cx);
        });
        self.focus_input(window, cx);
        cx.notify();
    }

    /// Silent rewrite of the composer draft into plain text (`@` chips +
    /// paperclip attachments kept).
    fn request_improve_prompt(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_silent_prompt() {
            return false;
        }
        let content = self.input.read(cx).content();
        let tokens = content.tokens();
        let draft = text_without_tokens(content.text(), tokens);
        if draft.is_empty() {
            return false;
        }
        self.start_silent(
            build_improve_prompt(&draft),
            SilentTurn::Improve {
                text: String::new(),
            },
            cx,
        )
    }

    /// Abort an in-flight silent turn (Improve cancel / tools / disconnect).
    ///
    /// Does not cancel the open chat turn — only throwaway silent sessions.
    fn abort_silent(&mut self, cx: &mut Context<Self>) {
        if self.silent.is_none() {
            return;
        }
        if let Some(connection) = &self.connection {
            connection.cancel_silent();
        }
        self.finish_silent(false, cx);
        cx.notify();
    }

    /// Prompt box (the app focuses it when showing the panel).
    pub fn input(&self) -> &Entity<TextareaState> {
        &self.input
    }

    fn focus_input(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::PickAgent) {
            return;
        }
        self.start_resolved(cx);
    }

    /// True while the Claude / Cursor picker is showing (no agent chosen yet).
    pub fn is_awaiting_pick(&self) -> bool {
        matches!(self.status, Status::PickAgent)
    }

    /// Resolve / Install / spawn (skips the Claude vs Cursor picker).
    fn start_resolved(&mut self, cx: &mut Context<Self>) {
        self.disconnect(cx);
        if self.roots.is_empty() {
            self.status = Status::Idle;
            cx.notify();
            return;
        }
        let roots = self.roots.clone();
        #[cfg(test)]
        if let Some(connection) = acp::testing::connection(roots.clone()) {
            self.attach(connection, cx);
            return;
        }
        let launch = match acp::resolve(&self.settings) {
            Resolved::Launch(launch) => launch,
            Resolved::ClaudeNotInstalled | Resolved::CursorNotInstalled => {
                self.status = Status::NotInstalled;
                cx.notify();
                return;
            }
        };
        let auth_ids = std::mem::take(&mut self.pending_auth_ids);
        let connection = if auth_ids.is_empty() {
            AgentConnection::spawn(&launch, roots)
        } else {
            AgentConnection::spawn_auth(&launch, roots, auth_ids)
        };
        self.launch = Some(launch);
        self.attach(connection, cx);
    }

    /// First-open picker or header switch — app persists the workspace agent
    /// and remounts / connects under that slot.
    fn request_switch_agent(&mut self, agent: BuiltinAgent, cx: &mut Context<Self>) {
        if self.turn_running {
            return;
        }
        if builtin_agent(&self.settings) == Some(agent) && !matches!(self.status, Status::PickAgent)
        {
            return;
        }
        cx.emit(AgentPanelEvent::SwitchAgent(agent));
    }

    /// After the app remounted this panel for a picker / switch: Install or connect.
    /// Skips the empty-chat picker (the user already chose).
    pub fn begin_after_pick(&mut self, cx: &mut Context<Self>) {
        self.suspend_after_turn = false;
        match acp::resolve(&self.settings) {
            Resolved::ClaudeNotInstalled | Resolved::CursorNotInstalled => self.install(cx),
            Resolved::Launch(_) => self.start_resolved(cx),
        }
    }

    /// Pump `connection`'s events into this panel (tests attach fakes here).
    pub fn attach(&mut self, connection: AgentConnection, cx: &mut Context<Self>) {
        self.disconnect(cx);
        let events = connection.events.clone();
        self.connection = Some(connection);
        self.status = Status::Starting;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            while let Some(event) = next_event(&events, cx).await {
                let alive = this
                    .update(cx, |this, cx| {
                        if this.generation == generation {
                            this.handle_event(event, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Drop the connection (kills the agent) and cancel open prompts.
    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.fail_commit_jobs(cx);
        if self.silent.is_some() {
            self.finish_silent(false, cx);
        }
        self.connection = None;
        self.session = None;
        self.opening = None;
        self.opens_in_flight = 0;
        self.generation = self.generation.wrapping_add(1);
        self.turn_running = false;
        self.outbound.clear();
        self.pending_title = None;
        // Keep modes / config_options so the composer row does not vanish
        // (layout shift) while reconnecting; SessionOpened replaces them.
        self.compacting = false;
        // Keep usage_by_chat; live `usage` restored on reopen from that map.
        self.usage = None;
        // Slash catalog is per session — clear until the next update.
        self.available_commands.clear();
        self.slash = None;
        self.emit_promptability_changed(cx);
        self.cancel_pending_permissions(cx);
    }

    /// Mode / Model / … stay visible while Opening, but must not change.
    fn config_controls_locked(&self) -> bool {
        self.turn_running || !matches!(self.status, Status::Ready)
    }

    /// Ask the connected agent to open the active chat (or a new one).
    fn open_active(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.info.clone() else {
            return;
        };
        if self.connection.is_none() {
            return;
        }
        let open = match self.active_chat().map(str::to_owned) {
            // Same transcript still on screen: no replay needed.
            Some(id) if info.can_resume && self.transcript_of.as_deref() == Some(id.as_str()) => {
                SessionOpen::Resume(id)
            }
            Some(id) if info.can_load => SessionOpen::Load(id),
            _ => SessionOpen::New,
        };
        if !matches!(open, SessionOpen::Resume(_)) {
            self.cache_active_transcript(cx);
            self.clear_entries(cx);
            self.transcript_of = None;
        }
        // Replayed updates carry the chat's id before the open completes.
        self.session = match &open {
            SessionOpen::Load(id) | SessionOpen::Resume(id) => Some(id.clone()),
            SessionOpen::New => None,
        };
        self.compacting = false;
        self.usage = self
            .session
            .as_ref()
            .and_then(|id| self.usage_by_chat.get(id).copied());
        if self.usage.is_none() {
            self.ensure_usage_placeholder();
        }
        if let Some(connection) = &self.connection {
            connection.open(open.clone());
            self.opens_in_flight += 1;
        }
        self.opening = Some(open);
        self.status = Status::Opening;
        cx.notify();
    }

    /// Show at least `— / {size}` before the agent has sent `usage_update`.
    fn ensure_usage_placeholder(&mut self) {
        let size = estimate_context_window_size(&self.config_options);
        match &mut self.usage {
            Some(u) if u.used.is_some() => {}
            Some(u) => u.size = size,
            None => {
                self.usage = Some(ContextUsage { used: None, size });
            }
        }
    }

    /// Retry after a failure / login: reconnect, keeping the active chat.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.start(cx);
    }

    /// The login terminal exited: reconnect if we are still waiting on it.
    pub(crate) fn retry_after_login(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::LoginRequired(_)) {
            self.retry(cx);
        }
    }

    /// Header Plus / `⌘N`·`Ctrl+N` in the Agent key context.
    pub(crate) fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.turn_running {
            return;
        }
        self.pending_title = None;
        self.cache_active_transcript(cx);
        self.active = None;
        cx.emit(AgentPanelEvent::ChatsChanged);
        if matches!(self.status, Status::Ready | Status::Opening) {
            self.open_active(cx);
        } else {
            self.clear_entries(cx);
            self.transcript_of = None;
            self.start(cx);
        }
        self.focus_input(window, cx);
    }

    fn switch_chat(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.turn_running || self.active.as_deref() == Some(id.as_str()) {
            return;
        }
        if self.pending_title.as_deref() != Some(id.as_str()) {
            self.pending_title = None;
        }
        self.cache_active_transcript(cx);
        self.active = Some(id);
        cx.emit(AgentPanelEvent::ChatsChanged);
        if matches!(self.status, Status::Ready | Status::Opening) {
            self.open_active(cx);
        } else {
            self.start(cx);
        }
        self.focus_input(window, cx);
    }

    fn confirm_delete_chat(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .chats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let panel = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let panel = panel.clone();
            let id = id.clone();
            center_dialog(
                dialog
                    .title("Delete chat?")
                    .child(format!(
                        "“{title}” will be deleted from the agent's history."
                    ))
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("dialog-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("dialog-primary")
                                    .cursor_pointer()
                                    .danger()
                                    .label("Delete")
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let id = id.clone();
                                        _ = panel.update(cx, |this, cx| {
                                            this.delete_chat(id, window, cx);
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// `Some(generating)` while the Rename dialog is open (UI tests).
    #[cfg(test)]
    pub(crate) fn rename_dialog_generating(&self) -> Option<bool> {
        self.rename_dialog.as_ref().map(|d| d.generating)
    }

    pub(crate) fn confirm_rename_chat(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .chats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let can_generate = self.can_generate_title(&id, cx);
        let panel_entity = cx.entity();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        input.update(cx, |input, cx| input.focus(window, cx));
        self.rename_dialog = Some(RenameDialog {
            chat_id: id.clone(),
            generating: false,
            result: None,
        });
        let view = cx.new(|cx| RenameChatView {
            id,
            input,
            panel: panel_entity.downgrade(),
            can_generate,
            // Re-render the buttons when Generate starts / finishes.
            _sub: cx.observe(&panel_entity, |_, _, cx| cx.notify()),
        });
        window.open_dialog(cx, move |dialog, window, _| {
            center_dialog(dialog.title("Rename chat").child(view.clone()), window)
        });
    }

    /// Rename dialog → Generate: ask for a title and show it in the dialog's
    /// input (the chat is only renamed when the user clicks Rename).
    fn start_dialog_title(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.rename_dialog.as_mut() {
            dialog.generating = true;
            dialog.result = None;
        }
        if !self.begin_chat_title(id, window, cx) {
            if let Some(dialog) = self.rename_dialog.as_mut() {
                dialog.generating = false;
            }
            self.push_notice("Could not generate a title right now.", true, cx);
        }
        cx.notify();
    }

    /// The Rename dialog closed (Cancel / Rename): stop a title still being
    /// generated for it so it can never rename the chat behind the user's back.
    fn close_rename_dialog(&mut self, cx: &mut Context<Self>) {
        let generating = self.rename_dialog.take().is_some_and(|d| d.generating);
        if generating && matches!(self.silent, Some(SilentTurn::Title { dialog: true, .. })) {
            self.abort_silent(cx);
        }
        self.pending_title = None;
    }

    /// Local title only (ACP has no rename). Empty → keep current.
    pub fn rename_chat(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else {
            return;
        };
        if chat.title == title {
            return;
        }
        chat.title = title.to_owned();
        chat.updated = now_secs();
        self.needs_auto_title.remove(id);
        cx.emit(AgentPanelEvent::ChatsChanged);
        cx.notify();
    }

    fn set_mode(&mut self, mode_id: String, cx: &mut Context<Self>) {
        let Some(modes) = &mut self.modes else {
            return;
        };
        if modes.current_mode_id.0.as_ref() == mode_id {
            return;
        }
        modes.current_mode_id = mode_id.clone().into();
        if let Some(connection) = &self.connection {
            connection.set_mode(mode_id.clone());
        }
        self.remember_pref(None, Some(mode_id), cx);
        // Mode changes interact with Claude's `settings.json` model (often
        // `opusplan`) — keep the session aligned with our OpusPlan Switch.
        if self.is_claude_agent() {
            self.sync_model_after_mode_change(cx);
        }
        cx.notify();
    }

    /// Record a user pick (config option or legacy mode) for future chats.
    fn remember_pref(
        &mut self,
        config: Option<(String, AgentPrefValue)>,
        mode: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let before = self.prefs.clone();
        if let Some((id, value)) = config {
            self.prefs.config.insert(id, value);
        }
        if mode.is_some() {
            self.prefs.mode = mode;
        }
        if self.prefs != before {
            cx.emit(AgentPanelEvent::PrefsChanged);
        }
    }

    /// Push remembered choices into the chat that just opened, model first
    /// (it can change which efforts / modes exist). Skips values the agent
    /// no longer offers; the agent's reply stays the source of truth.
    fn apply_prefs(&mut self, cx: &mut Context<Self>) {
        let Some(connection) = &self.connection else {
            return;
        };
        // Capture before borrowing `config_options` mutably.
        let claude = self.is_claude_agent();
        if let Some(options) = &mut self.config_options {
            let mut order: Vec<usize> = (0..options.len()).collect();
            order.sort_by_key(|&i| options[i].category != Some(SessionConfigOptionCategory::Model));
            for i in order {
                let opt = &mut options[i];
                let id = opt.id.to_string();
                let Some(want) = self.prefs.config.get(&id) else {
                    continue;
                };
                match (&mut opt.kind, want) {
                    (SessionConfigKind::Boolean(b), AgentPrefValue::Bool(on)) => {
                        if b.current_value != *on {
                            b.current_value = *on;
                            connection.set_config_bool(id, *on);
                        }
                    }
                    (SessionConfigKind::Select(_), AgentPrefValue::Value(value)) => {
                        // Claude OpusPlan prefs must not pin Cursor / other agents
                        // to a model id they don't own (or hide their Model row).
                        if !claude && is_opusplan_model_id(value) {
                            continue;
                        }
                        let valid = select_from_option(opt).is_some_and(|s| {
                            s.current != *value && s.choices.iter().any(|(v, _)| v == value)
                        });
                        let is_mode = opt.category == Some(SessionConfigOptionCategory::Mode);
                        if valid && let SessionConfigKind::Select(select) = &mut opt.kind {
                            select.current_value = value.clone().into();
                            connection.set_config(id, value.clone());
                            // Keep legacy mode state in sync, as the picker does.
                            if is_mode && let Some(modes) = &mut self.modes {
                                modes.current_mode_id = value.clone().into();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if let (Some(modes), Some(want)) = (&mut self.modes, &self.prefs.mode)
            && modes.current_mode_id.0.as_ref() != want
            && modes
                .available_modes
                .iter()
                .any(|m| m.id.0.as_ref() == want)
        {
            modes.current_mode_id = want.clone().into();
            connection.set_mode(want.clone());
        }
        cx.notify();
    }

    fn set_config_value(&mut self, config_id: String, value: String, cx: &mut Context<Self>) {
        let is_mode = self.config_options.as_ref().is_some_and(|opts| {
            opts.iter().any(|o| {
                o.id.0.as_ref() == config_id
                    && o.category == Some(SessionConfigOptionCategory::Mode)
            })
        });
        let is_model = self.config_options.as_ref().is_some_and(|opts| {
            opts.iter().any(|o| {
                o.id.0.as_ref() == config_id
                    && (o.category == Some(SessionConfigOptionCategory::Model)
                        || o.id.0.as_ref() == "model")
            })
        });
        // Optimistic label update; agent reply / ConfigOptionUpdate is source of truth.
        if let Some(options) = &mut self.config_options
            && let Some(opt) = options.iter_mut().find(|o| o.id.0.as_ref() == config_id)
            && let SessionConfigKind::Select(select) = &mut opt.kind
        {
            select.current_value = value.clone().into();
        }
        // Cursor re-fetches its model catalog on every model set_config — paint
        // cached Fast/Context/Effort for this model immediately when we have them;
        // otherwise drop stale params so the UI does not show the previous
        // model's toggles until the reply arrives.
        if is_model {
            if self.model_param_cache.contains_key(&value) {
                self.apply_cached_model_params(&value);
            } else if let Some(options) = &mut self.config_options {
                options.retain(|o| !is_model_parameter_option(o));
            }
        }
        if let Some(connection) = &self.connection {
            connection.set_config(config_id.clone(), value.clone());
        }
        self.remember_pref(Some((config_id, AgentPrefValue::Value(value))), None, cx);
        if is_mode {
            self.sync_model_after_mode_change(cx);
        }
        cx.notify();
    }

    /// Swap Fast/Context/Effort from [`Self::model_param_cache`] (keep Mode/Model).
    fn apply_cached_model_params(&mut self, model_id: &str) {
        let Some(cached) = self.model_param_cache.get(model_id).cloned() else {
            return;
        };
        let Some(options) = &mut self.config_options else {
            return;
        };
        options.retain(|o| !is_model_parameter_option(o));
        options.extend(cached);
    }

    /// Remember the current model's ModelConfig / ThoughtLevel / Fast rows.
    fn cache_current_model_params(&mut self) {
        let Some(model_id) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )
        .map(|m| m.current) else {
            return;
        };
        let Some(options) = &self.config_options else {
            return;
        };
        let params: Vec<SessionConfigOption> = options
            .iter()
            .filter(|o| is_model_parameter_option(o))
            .cloned()
            .collect();
        if !params.is_empty() {
            self.model_param_cache.insert(model_id, params);
        }
    }

    /// After Mode changes (and on session open): OpusPlan on → pin `opusplan`; off → pin the concrete
    /// Model from prefs so `~/.claude/settings.json` `"model":"opusplan"` cannot
    /// take over when the Switch is off.
    fn sync_model_after_mode_change(&mut self, cx: &mut Context<Self>) {
        if prefs_want_opusplan(&self.prefs) {
            self.wire_model_id(self.preferred_opusplan_id(), cx);
        } else {
            self.wire_model_id(self.preferred_concrete_model_id(), cx);
        }
    }

    fn preferred_opusplan_id(&self) -> Option<String> {
        let model = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )?;
        find_opusplan_choice(&self.config_options)?;
        let prefer_1m = match self.prefs.config.get("model") {
            Some(AgentPrefValue::Value(id)) => id.to_ascii_lowercase().contains("[1m]"),
            _ => false,
        };
        pick_opusplan_id(&model.choices, prefer_1m)
    }

    fn preferred_concrete_model_id(&self) -> Option<String> {
        let model = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )?;
        if let Some(AgentPrefValue::Value(id)) = self.prefs.config.get("model")
            && !is_opusplan_model_id(id)
            && model.choices.iter().any(|(c, _)| c == id)
        {
            return Some(id.clone());
        }
        if !is_opusplan_model_id(&model.current) {
            return Some(model.current.clone());
        }
        model
            .choices
            .iter()
            .find(|(c, n)| !is_opusplan_model_choice(c, n))
            .map(|(c, _)| c.clone())
    }

    /// `session/set_config_option` for Model without rewriting prefs.
    /// Always sends — Mode changes must override Claude `settings.json` model.
    fn wire_model_id(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let Some(id) = id else {
            return;
        };
        let Some(model) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        ) else {
            return;
        };
        if let Some(options) = &mut self.config_options
            && let Some(opt) = options
                .iter_mut()
                .find(|o| o.id.0.as_ref() == model.config_id)
            && let SessionConfigKind::Select(select) = &mut opt.kind
        {
            select.current_value = id.clone().into();
        }
        if let Some(connection) = &self.connection {
            connection.set_config(model.config_id, id);
        }
        cx.notify();
    }

    fn set_config_bool(&mut self, config_id: String, value: bool, cx: &mut Context<Self>) {
        if let Some(options) = &mut self.config_options
            && let Some(opt) = options.iter_mut().find(|o| o.id.0.as_ref() == config_id)
            && let SessionConfigKind::Boolean(b) = &mut opt.kind
        {
            b.current_value = value;
        }
        if let Some(connection) = &self.connection {
            connection.set_config_bool(config_id.clone(), value);
        }
        self.remember_pref(Some((config_id, AgentPrefValue::Bool(value))), None, cx);
        cx.notify();
    }

    fn set_fast_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(opt) = find_fast_option(&self.config_options) else {
            return;
        };
        let config_id = opt.id.to_string();
        match &opt.kind {
            SessionConfigKind::Boolean(_) => self.set_config_bool(config_id, on, cx),
            SessionConfigKind::Select(_) => {
                let Some(value) = fast_select_value(opt, on) else {
                    return;
                };
                self.set_config_value(config_id, value, cx);
            }
            _ => {}
        }
    }

    /// Select Claude's `opusplan` Model alias (Opus in Plan, Sonnet otherwise).
    fn set_opusplan_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if !self.is_claude_agent() {
            return;
        }
        let Some(model) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        ) else {
            return;
        };
        if find_opusplan_choice(&self.config_options).is_none() {
            return;
        }
        if on {
            // Sticky prefs may already be on while Claude shows a resolved id.
            if prefs_want_opusplan(&self.prefs) {
                return;
            }
            if is_opusplan_model_id(&model.current) {
                // Live alias without prefs (e.g. agent default) — pin prefs.
                self.set_config_value(model.config_id, model.current.clone(), cx);
                return;
            }
            let prefer_1m = context_from_model_id(&model.current).as_deref() == Some("1M")
                || model_family_split(&self.config_options)
                    .and_then(|s| s.context_label)
                    .as_deref()
                    == Some("1M");
            let Some(id) = pick_opusplan_id(&model.choices, prefer_1m) else {
                return;
            };
            self.prefs.model_before_opusplan = Some(model.current.clone());
            self.set_config_value(model.config_id, id, cx);
        } else {
            if !prefs_want_opusplan(&self.prefs) && !is_opusplan_model_id(&model.current) {
                return;
            }
            let restore = self
                .prefs
                .model_before_opusplan
                .take()
                .filter(|id| model.choices.iter().any(|(c, _)| c == id));
            let id = restore.or_else(|| {
                if !is_opusplan_model_id(&model.current) {
                    // Already resolved away — keep live current, clear sticky prefs.
                    Some(model.current.clone())
                } else {
                    model
                        .choices
                        .iter()
                        .find(|(c, n)| !is_opusplan_model_choice(c, n))
                        .map(|(c, _)| c.clone())
                }
            });
            let Some(id) = id else {
                return;
            };
            self.set_config_value(model.config_id, id, cx);
        }
    }

    fn delete_chat(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.turn_running && self.active.as_deref() == Some(id.as_str()) {
            return;
        }
        if let Some(connection) = &self.connection
            && self.info.as_ref().is_some_and(|i| i.can_delete)
        {
            connection.delete(id.clone());
        }
        self.chats.retain(|c| c.id != id);
        if self.active.as_deref() == Some(id.as_str()) {
            self.new_chat(window, cx);
        }
        cx.emit(AgentPanelEvent::ChatsChanged);
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        self.status = Status::Installing;
        self.install_error = None;
        cx.notify();
        let cursor = self
            .settings
            .command
            .as_deref()
            .map(str::trim)
            .is_some_and(|c| c == CURSOR_COMMAND);
        let task = cx.background_spawn(async move {
            if cursor {
                acp::install_cursor()
            } else {
                acp::install_claude()
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.start(cx),
                Err(err) => {
                    this.status = Status::NotInstalled;
                    this.install_error = Some(err.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn login(&mut self, method: &LoginMethod, cx: &mut Context<Self>) {
        let Some(launch) = &self.launch else {
            return;
        };
        if let Some(id) = &method.method_id {
            self.pending_auth_ids = vec![id.clone()];
        }
        // Agent-only methods with no CLI args: just Retry (authenticate on connect).
        if method.args.is_empty() && method.method_id.is_some() {
            self.retry(cx);
            return;
        }
        let mut env: Vec<(String, String)> = launch
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        env.extend(method.env.iter().map(|(k, v)| (k.clone(), v.clone())));
        let args = if method.replace_args {
            method.args.clone()
        } else {
            let mut args = launch.args.clone();
            args.extend(method.args.iter().cloned());
            args
        };
        cx.emit(AgentPanelEvent::Login {
            title: method.name.clone(),
            command: TerminalCommand {
                program: launch.command.clone(),
                args,
                env,
            },
        });
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.status, Status::Ready) {
            return;
        }
        let content = self.input.read(cx).content();
        let tokens = content.tokens().to_vec();
        let text = text_without_tokens(content.text(), &tokens);
        if text.is_empty() && self.attachments.is_empty() && tokens.is_empty() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.connection.is_none() {
            return;
        }
        let attachments = std::mem::take(&mut self.attachments);
        let thumbs = std::mem::take(&mut self.attachment_thumbs);
        self.mention = None;
        self.slash = None;
        let caps = self.prompt_caps();
        // Inline `@` tokens in the prompt → ACP blocks, kept at the spot the
        // user typed them. Paperclip chips and leftover typed `@rel` paths
        // have no spot, so they lead.
        let raw = content.text();
        let mut spans: Vec<_> = tokens.iter().collect();
        spans.sort_by_key(|s| s.range().start);
        let mut inline = Vec::new();
        let mut cursor = 0;
        for span in spans {
            let range = span.range();
            if range.start < cursor || range.end > raw.len() {
                continue;
            }
            inline.push(prompt::Piece::Text(raw[cursor..range.start].to_owned()));
            if let Some(a) = prompt::attachment_from_path(Path::new(span.token().id().as_ref())) {
                inline.push(prompt::Piece::Attach(a));
            }
            cursor = range.end;
        }
        inline.push(prompt::Piece::Text(raw[cursor..].to_owned()));
        let inline_att = |p: &Path| {
            inline.iter().any(|piece| {
                matches!(piece, prompt::Piece::Attach(a) if prompt::attachment_path(a) == Some(p))
            })
        };
        let mut leading: Vec<_> = attachments
            .iter()
            .filter(|a| prompt::attachment_path(a).is_none_or(|p| !inline_att(p)))
            .cloned()
            .collect();
        let mut typed = Vec::new();
        for path in mention::paths_in_text(&self.roots, raw) {
            if let Some(a) = prompt::attachment_from_path(&path) {
                typed.push(a);
            }
        }
        leading = prompt::merge_attachments(leading, typed);
        leading.retain(|a| prompt::attachment_path(a).is_none_or(|p| !inline_att(p)));
        let mut pieces: Vec<_> = leading.iter().cloned().map(prompt::Piece::Attach).collect();
        pieces.extend(inline);
        let for_wire: Vec<_> = pieces
            .iter()
            .filter_map(|p| match p {
                prompt::Piece::Attach(a) => Some(a.clone()),
                prompt::Piece::Text(_) => None,
            })
            .collect();
        let blocks = prompt::build_blocks_ordered(&pieces, caps);
        if blocks.is_empty() {
            self.attachments = attachments;
            self.attachment_thumbs = thumbs;
            return;
        }
        let title = if text.is_empty() {
            display_user_message(&text, &for_wire)
        } else {
            text.clone()
        };
        let mut refs = user_refs_from_mention_tokens(content.text(), &tokens);
        refs.extend(user_refs_from(&attachments, &thumbs));
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));

        // Busy user turn: queue without a transcript bubble yet so the current
        // reply stays contiguous; drain pushes User + prompts. Silent jobs use
        // a throwaway session — home Send is allowed concurrently.
        if self.turn_running {
            self.outbound.push_back(QueuedPrompt {
                title,
                text,
                refs,
                blocks,
            });
            cx.notify();
            return;
        }

        let Some(connection) = &self.connection else {
            return;
        };
        connection.prompt(blocks);
        self.turn_running = true;
        self.begin_turn_file_tracking();
        self.touch_chat(&session, Some(&title));
        cx.emit(AgentPanelEvent::ChatsChanged);
        self.push_entry(
            Entry::User {
                text: text.into(),
                refs,
            },
            cx,
        );
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        cx.notify();
    }

    /// How many prompts are waiting for the current turn (tests).
    #[cfg(test)]
    pub fn outbound_queue_len(&self) -> usize {
        self.outbound.len()
    }

    /// Preview lines for the outbound queue strip (tests).
    #[cfg(test)]
    pub fn outbound_previews(&self) -> Vec<String> {
        self.outbound.iter().map(queued_preview).collect()
    }

    /// Drop a queued prompt by index (composer queue strip).
    fn remove_outbound(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.outbound.len() {
            self.outbound.remove(index);
            cx.notify();
        }
    }

    /// Remove a queued prompt from tests (same path as the strip `CircleX`).
    #[cfg(test)]
    pub fn remove_outbound_for_test(&mut self, index: usize, cx: &mut Context<Self>) {
        self.remove_outbound(index, cx);
    }

    /// Send the next queued prompt, if any and idle.
    fn drain_outbound_queue(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.outbound.pop_front() else {
            return;
        };
        self.send_queued_prompt(item, cx);
        cx.notify();
    }

    /// Clipboard paste into the composer: images and dropped file paths become chips.
    fn handle_composer_paste(
        &mut self,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut consumed = false;
        for entry in item.entries() {
            match entry {
                gpui_kit::ClipboardEntry::Image(image) => {
                    let mime = image.format.mime_type();
                    let label = format!("paste.{}", image.format.extension());
                    self.attach_context(image_from_bytes(mime, &image.bytes, label), cx);
                    consumed = true;
                }
                gpui_kit::ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths() {
                        if let Some(image) = image_from_path(path) {
                            self.attach_context(image, cx);
                            consumed = true;
                        } else if path.is_file() {
                            let text = std::fs::read_to_string(path).ok();
                            self.attach_context(
                                Attachment::File {
                                    path: path.to_path_buf(),
                                    text,
                                    selection: None,
                                },
                                cx,
                            );
                            consumed = true;
                        } else if path.is_dir() {
                            self.attach_context(
                                Attachment::File {
                                    path: path.to_path_buf(),
                                    text: None,
                                    selection: None,
                                },
                                cx,
                            );
                            consumed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        consumed
    }

    /// Move `id` to the front of the index (adding it on its first prompt).
    fn touch_chat(&mut self, id: &str, first_prompt: Option<&str>) {
        let mut chat = match self.chats.iter().position(|c| c.id == id) {
            Some(ix) => self.chats.remove(ix),
            None => {
                // Placeholder until the first turn finishes → auto title.
                self.needs_auto_title.insert(id.to_owned());
                AgentChat {
                    id: id.to_owned(),
                    title: chat_title(first_prompt.unwrap_or("")),
                    ..Default::default()
                }
            }
        };
        chat.updated = now_secs();
        self.chats.insert(0, chat);
        self.chats.truncate(MAX_AGENT_CHATS);
        self.active = Some(id.to_owned());
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = &self.connection {
            connection.cancel();
        }
        // ACP: the client answers open permission prompts with Cancelled.
        self.cancel_pending_permissions(cx);
        self.cancel_pending_create_plans(cx);
        cx.notify();
    }

    fn cancel_pending_permissions(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.entries.len() {
            if let Entry::Tool(tool) = &mut self.entries[ix]
                && let Some(pending) = tool.permission.take()
            {
                let _ = pending.reply.send(None);
                self.touched(ix, cx);
            }
        }
    }

    fn cancel_pending_create_plans(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.entries.len() {
            if let Entry::CursorPlan(plan) = &mut self.entries[ix]
                && let Some(reply) = plan.reply.take()
            {
                let _ = reply.send(CursorCreatePlanOutcome::cancelled());
                self.touched(ix, cx);
            }
        }
    }

    fn push_create_plan(&mut self, ask: CreatePlanAsk, cx: &mut Context<Self>) {
        let CreatePlanAsk {
            tool_call_id,
            name,
            overview,
            plan,
            todos,
            reply,
        } = ask;
        let plan_view = cx.new(|cx| TextViewState::markdown(&plan, cx).selectable(true));
        let file = save_plan_file(&tool_call_id, &plan);
        let in_editor = file.is_some();
        if let Some(path) = file {
            cx.emit(AgentPanelEvent::OpenPlan(path));
        }
        self.push_entry(
            Entry::CursorPlan(CursorPlanEntry {
                tool_call_id,
                name: name.map(Into::into),
                overview: overview.map(Into::into),
                plan: plan_view,
                in_editor,
                todos: todos
                    .into_iter()
                    .map(|t| (SharedString::from(t.content), t.status))
                    .collect(),
                reply: Some(reply),
            }),
            cx,
        );
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    /// Build it — accept plan, switch to Agent mode, then continue executing.
    ///
    /// Cursor ends the prompt turn after `create_plan` accept — it does not
    /// keep building in the same turn. Always queue/send a continue prompt
    /// (HAPI plan→execute handoff); if the create_plan turn is still open,
    /// wait for `TurnEnded` via the outbound queue.
    fn build_create_plan(&mut self, tool_call_id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.entries.iter().rposition(|e| match e {
            Entry::CursorPlan(p) => p.tool_call_id == tool_call_id && p.reply.is_some(),
            _ => false,
        }) else {
            return;
        };
        let Some(reply) = (if let Entry::CursorPlan(p) = &mut self.entries[ix] {
            p.reply.take()
        } else {
            None
        }) else {
            return;
        };
        // Mode first so the continue turn is already Agent when it starts.
        self.switch_to_agent_mode(cx);
        let _ = reply.send(CursorCreatePlanOutcome::accepted());
        self.touched(ix, cx);
        self.queue_or_send_plan_continue(cx);
        cx.notify();
    }

    fn reject_create_plan(&mut self, tool_call_id: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.entries.iter().rposition(|e| match e {
            Entry::CursorPlan(p) => p.tool_call_id == tool_call_id && p.reply.is_some(),
            _ => false,
        }) else {
            return;
        };
        if let Entry::CursorPlan(p) = &mut self.entries[ix]
            && let Some(reply) = p.reply.take()
        {
            let _ = reply.send(CursorCreatePlanOutcome::rejected("Rejected"));
        }
        self.touched(ix, cx);
        // Rejecting ends the turn: don't let the agent carry on without a plan.
        self.stop(cx);
    }

    /// Prefer Mode config / legacy modes named `agent`.
    fn switch_to_agent_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Mode),
            "mode",
        ) && let Some((id, _)) = sel.choices.iter().find(|(id, name)| {
            id.eq_ignore_ascii_case("agent") || name.eq_ignore_ascii_case("Agent")
        }) {
            // Keep legacy mode state in sync (same as the Mode picker).
            if let Some(modes) = &mut self.modes {
                modes.current_mode_id = id.clone().into();
            }
            self.set_config_value(sel.config_id.clone(), id.clone(), cx);
            return;
        }
        if let Some(modes) = &self.modes
            && let Some(m) = modes.available_modes.iter().find(|m| {
                m.id.0.as_ref().eq_ignore_ascii_case("agent")
                    || m.name.eq_ignore_ascii_case("Agent")
            })
        {
            self.set_mode(m.id.to_string(), cx);
        }
    }

    fn plan_continue_prompt() -> QueuedPrompt {
        let text =
            "Plan approved. Continue executing the plan toward the original request.".to_owned();
        QueuedPrompt {
            title: "Build it".into(),
            text: text.clone(),
            refs: Vec::new(),
            blocks: vec![ContentBlock::Text(TextContent::new(text))],
        }
    }

    /// After Build: queue if the create_plan turn is still open, else send now.
    fn queue_or_send_plan_continue(&mut self, cx: &mut Context<Self>) {
        let item = Self::plan_continue_prompt();
        if self.turn_running {
            // Front of the queue — Build beats any typed follow-ups.
            self.outbound.push_front(item);
            cx.notify();
            return;
        }
        self.send_queued_prompt(item, cx);
    }

    fn send_queued_prompt(&mut self, item: QueuedPrompt, cx: &mut Context<Self>) {
        if !self.can_prompt() {
            self.outbound.push_front(item);
            return;
        }
        let Some(connection) = &self.connection else {
            self.outbound.push_front(item);
            return;
        };
        let Some(session) = self.session.clone() else {
            self.outbound.push_front(item);
            return;
        };
        connection.prompt(item.blocks);
        self.turn_running = true;
        self.begin_turn_file_tracking();
        self.touch_chat(&session, Some(&item.title));
        cx.emit(AgentPanelEvent::ChatsChanged);
        self.push_entry(
            Entry::User {
                text: item.text.into(),
                refs: item.refs,
            },
            cx,
        );
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    fn answer_permission(
        &mut self,
        tool_id: &ToolCallId,
        option: PermissionOptionId,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tool_index(tool_id) else {
            return;
        };
        if let Entry::Tool(tool) = &mut self.entries[ix]
            && let Some(pending) = tool.permission.take()
        {
            let _ = pending.reply.send(Some(option));
        }
        self.touched(ix, cx);
        cx.notify();
    }

    fn subagent_index(&self, session_id: &str) -> Option<usize> {
        self.entries.iter().rposition(|e| match e {
            Entry::Subagent(s) => s.id == session_id,
            _ => false,
        })
    }

    fn apply_subagent_update(
        &mut self,
        update: crate::acp::schema::SubagentUpdate,
        cx: &mut Context<Self>,
    ) {
        let id = update.session_id.to_string();
        let work = if update.state.is_undefined() {
            None
        } else if update.state.is_null() {
            Some(SubagentWork::Unknown)
        } else {
            match update.state.value() {
                Some(StateUpdate::Running(_)) => Some(SubagentWork::Running),
                Some(StateUpdate::RequiresAction(_)) => Some(SubagentWork::RequiresAction),
                Some(StateUpdate::Idle(_)) => Some(SubagentWork::Idle),
                Some(StateUpdate::Unknown(_)) | Some(StateUpdate::Other(_)) => {
                    Some(SubagentWork::Unknown)
                }
                None => None,
                _ => Some(SubagentWork::Unknown),
            }
        };
        // Omitted = unchanged; null = clear; value = replace.
        let title_patch = if update.title.is_undefined() {
            None
        } else if update.title.is_null() {
            Some(None)
        } else {
            update
                .title
                .value()
                .map(|t| Some(SharedString::from(t.clone())))
        };
        let desc_patch = if update.description.is_undefined() {
            None
        } else if update.description.is_null() {
            Some(None)
        } else {
            update
                .description
                .value()
                .map(|t| Some(SharedString::from(t.clone())))
        };

        if let Some(ix) = self.subagent_index(&id) {
            if let Entry::Subagent(entry) = &mut self.entries[ix] {
                if let Some(Some(t)) = title_patch {
                    entry.title = t;
                } else if let Some(None) = title_patch {
                    entry.title = "Subagent".into();
                }
                if let Some(d) = desc_patch {
                    entry.description = d;
                }
                if let Some(w) = work {
                    entry.work = w;
                    if matches!(w, SubagentWork::Idle) {
                        entry.activity = None;
                    }
                }
            }
            self.touched(ix, cx);
            cx.notify();
            return;
        }

        let title = match title_patch {
            Some(Some(t)) => t,
            _ => "Subagent".into(),
        };
        let description = desc_patch.unwrap_or_default();
        self.push_entry(
            Entry::Subagent(SubagentEntry {
                id,
                title,
                description,
                work: work.unwrap_or(SubagentWork::Running),
                activity: None,
            }),
            cx,
        );
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        cx.notify();
    }

    /// Tool / status traffic on a child session → update that subagent's row.
    fn apply_subagent_child_update(
        &mut self,
        session: &str,
        update: SessionUpdate,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.subagent_index(session) else {
            return;
        };
        let activity = match update {
            SessionUpdate::ToolCall(call) => Some(SharedString::from(call.title)),
            SessionUpdate::ToolCallUpdate(u) => u.fields.title.map(SharedString::from),
            SessionUpdate::AgentThoughtChunk(_) => Some("Thinking…".into()),
            SessionUpdate::AgentMessageChunk(_) => Some("Writing…".into()),
            _ => None,
        };
        let Some(activity) = activity else {
            return;
        };
        if let Entry::Subagent(entry) = &mut self.entries[ix] {
            entry.activity = Some(activity);
            if matches!(entry.work, SubagentWork::Idle | SubagentWork::Unknown) {
                entry.work = SubagentWork::Running;
            }
        }
        self.touched(ix, cx);
        cx.notify();
    }

    /// Open-chat turn ended (not a throwaway silent job).
    fn home_turn_finished(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.turn_running = false;
        self.flush_turn_file_changes(cx);
        if self.reconnect_after_turn
            && !self.suspend_after_turn
            && self.silent.is_none()
            && self.commit_jobs.is_empty()
        {
            // Reconnect drops the connection (and the outbound queue).
            self.reconnect_after_turn = false;
            self.start(cx);
        } else if self.suspend_after_turn && self.silent.is_none() && self.commit_jobs.is_empty() {
            self.suspend_after_turn = false;
            self.disconnect(cx);
            self.status = Status::Suspended;
        } else {
            self.cache_active_transcript(cx);
            self.drain_outbound_queue(cx);
            if ok {
                self.maybe_auto_title_after_turn(cx);
            }
        }
        self.emit_promptability_changed(cx);
    }

    /// Throwaway silent job ended (Improve / title / Suggest).
    fn silent_job_finished(&mut self, ok: bool, cx: &mut Context<Self>) {
        // Resolve before reconnect/suspend so Git still gets a Suggest result.
        self.finish_silent(ok, cx);
        self.resume_after_silent(cx);
    }

    /// After a silent job ends: run deferred reconnect / suspend / queued
    /// prompts once no other silent job (e.g. Suggest in another repo) is left.
    fn resume_after_silent(&mut self, cx: &mut Context<Self>) {
        let idle = !self.turn_running && self.commit_jobs.is_empty() && self.silent.is_none();
        if idle && self.reconnect_after_turn && !self.suspend_after_turn {
            self.reconnect_after_turn = false;
            self.start(cx);
        } else if idle && self.suspend_after_turn {
            self.suspend_after_turn = false;
            self.disconnect(cx);
            self.status = Status::Suspended;
        } else if !self.turn_running {
            self.drain_outbound_queue(cx);
        }
        self.emit_promptability_changed(cx);
    }

    /// Clear prior turn file state; snapshot git dirties for shell-edit detection.
    fn begin_turn_file_tracking(&mut self) {
        self.pending_file_change_restore = false;
        self.turn_file_changes.clear();
        self.turn_git_baseline = Some(snapshot_dirty_contents(&self.roots));
    }

    /// Record a successful `fs/write_text_file` for the turn summary card.
    pub fn note_file_write(
        &mut self,
        path: PathBuf,
        before: String,
        after: String,
        cx: &mut Context<Self>,
    ) {
        if !self.tracking_file_changes() {
            return;
        }
        match self.turn_file_changes.get_mut(&path) {
            Some(pending) => {
                pending.latest = after;
                pending.deleted = false;
            }
            None => {
                self.turn_file_changes.insert(
                    path.clone(),
                    PendingFileChange {
                        path,
                        baseline: before,
                        latest: after,
                        deleted: false,
                    },
                );
            }
        }
        cx.notify();
    }

    /// Snapshot baseline early so a completed delete still has line counts.
    fn ensure_turn_file_baseline(&mut self, path: &Path) {
        if !self.tracking_file_changes() || self.turn_file_changes.contains_key(path) {
            return;
        }
        let baseline = std::fs::read_to_string(path).unwrap_or_default();
        self.turn_file_changes.insert(
            path.to_path_buf(),
            PendingFileChange {
                path: path.to_path_buf(),
                baseline: baseline.clone(),
                latest: baseline,
                deleted: false,
            },
        );
    }

    fn note_file_delete(&mut self, path: PathBuf) {
        if !self.tracking_file_changes() {
            return;
        }
        self.ensure_turn_file_baseline(&path);
        if let Some(pending) = self.turn_file_changes.get_mut(&path) {
            pending.deleted = true;
            pending.latest.clear();
        }
    }

    fn track_tool_file_change(
        &mut self,
        kind: ToolKind,
        status: ToolCallStatus,
        location: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = location else {
            return;
        };
        match kind {
            // Claude often edits on disk and only notifies via ToolCall (no
            // `fs/write_text_file`) — snapshot early, re-read on Completed.
            ToolKind::Edit | ToolKind::Move => {
                self.ensure_turn_file_baseline(path);
                if matches!(status, ToolCallStatus::Completed) {
                    self.refresh_turn_file_latest(path);
                    cx.emit(AgentPanelEvent::WorkspaceTouched);
                }
            }
            ToolKind::Delete => {
                self.ensure_turn_file_baseline(path);
                if matches!(status, ToolCallStatus::Completed) {
                    self.note_file_delete(path.to_path_buf());
                    cx.emit(AgentPanelEvent::WorkspaceTouched);
                }
            }
            _ => {}
        }
    }

    /// After an Edit/Move tool finishes, pull the on-disk text for +/- counts.
    fn refresh_turn_file_latest(&mut self, path: &Path) {
        if !self.tracking_file_changes() {
            return;
        }
        let latest = std::fs::read_to_string(path).unwrap_or_default();
        if let Some(pending) = self.turn_file_changes.get_mut(path) {
            pending.latest = latest;
            pending.deleted = false;
        }
    }

    fn flush_turn_file_changes(&mut self, cx: &mut Context<Self>) {
        // Shell create/edit/delete never sends WriteFile / Edit — merge git delta.
        if let Some(baseline) = self.turn_git_baseline.take() {
            for delta in worktree_deltas_since_turn(&self.roots, &baseline) {
                let deleted = delta.after.is_empty() && !delta.before.is_empty();
                self.turn_file_changes.insert(
                    delta.path.clone(),
                    PendingFileChange {
                        path: delta.path,
                        baseline: delta.before,
                        latest: delta.after,
                        deleted,
                    },
                );
            }
        }
        let pending = std::mem::take(&mut self.turn_file_changes);
        if !pending.is_empty() {
            let mut files: Vec<FileChangeRow> = pending.into_values().map(|p| p.row()).collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            // Drop no-ops (write same content, or delete already-empty).
            files.retain(|f| f.added > 0 || f.removed > 0 || f.deleted);
            if !files.is_empty() {
                // User count already includes this turn's bubble.
                let turn = self
                    .entries
                    .iter()
                    .filter(|e| matches!(e, Entry::User { .. }))
                    .count()
                    .saturating_sub(1) as u32;
                self.remember_file_changes(turn, &files, cx);
                self.push_entry(
                    Entry::FileChanges {
                        files,
                        expanded: false,
                    },
                    cx,
                );
            }
        }
        // Always refresh Source Control. `git push` / fetch / commit only
        // touch `.git` (FS watcher ignores it), so a worktree-delta-only
        // refresh left Push(N) / Pull(N) stale until manual Refresh.
        cx.emit(AgentPanelEvent::WorkspaceTouched);
    }

    /// Persist the card on the chat index so it survives `session/load` / restart.
    fn remember_file_changes(
        &mut self,
        turn: u32,
        files: &[FileChangeRow],
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.session.clone() else {
            return;
        };
        let Some(chat) = self.chats.iter_mut().find(|c| c.id == id) else {
            return;
        };
        chat.file_changes.retain(|c| c.turn != turn);
        chat.file_changes.push(AgentFileChangesCard {
            turn,
            files: files.iter().map(FileChangeRow::stored).collect(),
        });
        chat.file_changes.sort_by_key(|c| c.turn);
        cx.emit(AgentPanelEvent::ChatsChanged);
    }

    /// Splice stored **N Files** cards into the current transcript.
    ///
    /// Safe to call repeatedly while history is still streaming: strips any
    /// prior splice and rebuilds from `AgentChat.file_changes`.
    fn restore_file_change_cards(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.clone() else {
            return;
        };
        let Some(chat) = self.chats.iter().find(|c| c.id == id) else {
            return;
        };
        if chat.file_changes.is_empty() {
            self.pending_file_change_restore = false;
            return;
        }
        let max_turn = chat.file_changes.iter().map(|c| c.turn).max().unwrap_or(0);
        let mut by_turn: HashMap<u32, Vec<FileChangeRow>> = HashMap::new();
        for card in &chat.file_changes {
            by_turn.insert(
                card.turn,
                card.files
                    .iter()
                    .cloned()
                    .map(FileChangeRow::from_stored)
                    .collect(),
            );
        }
        // Drop a partial splice from an earlier attempt (SessionOpened raced).
        let old: Vec<_> = self
            .entries
            .drain(..)
            .filter(|e| !matches!(e, Entry::FileChanges { .. }))
            .collect();
        let mut out = Vec::with_capacity(old.len() + by_turn.len());
        let mut user_turn = 0u32;
        for entry in old {
            if matches!(entry, Entry::User { .. }) {
                if user_turn > 0
                    && let Some(files) = by_turn.remove(&(user_turn - 1))
                {
                    out.push(Entry::FileChanges {
                        files,
                        expanded: false,
                    });
                }
                out.push(entry);
                user_turn += 1;
            } else {
                out.push(entry);
            }
        }
        if user_turn > 0
            && let Some(files) = by_turn.remove(&(user_turn - 1))
        {
            out.push(Entry::FileChanges {
                files,
                expanded: false,
            });
        }
        // Cards are extra rows: tell the list, or its last rows (the newest
        // replies) stay beyond the item count and never render.
        let rows = out.len();
        self.entries = out;
        self.scroller.update(cx, |s, cx| s.reset(rows, cx));
        // Card for turn N needs N+1 user bubbles before we know the turn ended.
        if user_turn >= max_turn.saturating_add(1) {
            self.pending_file_change_restore = false;
        }
        cx.notify();
    }

    /// Replay must not snapshot today's disk into a historical turn.
    fn tracking_file_changes(&self) -> bool {
        self.silent.is_none()
            && !matches!(self.opening, Some(SessionOpen::Load(_)))
            && !self.pending_file_change_restore
    }

    fn toggle_file_changes(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(Entry::FileChanges { expanded, .. }) = self.entries.get_mut(ix) {
            *expanded = !*expanded;
            self.touched(ix, cx);
            cx.notify();
        }
    }

    /// Latest non-empty **N Files** card (sticky strip above the composer).
    fn latest_file_changes(&self) -> Option<(usize, &[FileChangeRow], bool)> {
        self.entries
            .iter()
            .enumerate()
            .rev()
            .find_map(|(ix, e)| match e {
                Entry::FileChanges { files, expanded } if !files.is_empty() => {
                    Some((ix, files.as_slice(), *expanded))
                }
                _ => None,
            })
    }

    /// Source Control discarded these paths — drop them from **N Files** cards.
    pub fn note_discarded_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let drop = |p: &Path| paths.iter().any(|d| d == p);
        self.prune_file_change_paths(drop, cx);
    }

    /// Discard All in a repo — drop every card row under that root.
    pub fn note_discarded_repo(&mut self, root: &Path, cx: &mut Context<Self>) {
        let drop = |p: &Path| p.starts_with(root);
        self.prune_file_change_paths(drop, cx);
    }

    fn prune_file_change_paths(
        &mut self,
        mut drop: impl FnMut(&Path) -> bool,
        cx: &mut Context<Self>,
    ) {
        for entry in &mut self.entries {
            if let Entry::FileChanges { files, .. } = entry {
                files.retain(|f| !drop(&f.path));
            }
        }
        for chat in &mut self.chats {
            for card in &mut chat.file_changes {
                card.files.retain(|f| !drop(&f.path));
            }
            chat.file_changes.retain(|c| !c.files.is_empty());
        }
        cx.emit(AgentPanelEvent::ChatsChanged);
        cx.notify();
    }

    /// Pinned on top of the composer (input) so it stays reachable while chatting.
    fn render_sticky_file_changes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ix, files, expanded) = self.latest_file_changes()?;
        let panel = cx.entity().downgrade();
        Some(render_file_changes(&panel, ix, files, expanded, cx))
    }

    /// Count an open's answer; `true` if a newer open is still pending.
    fn take_stale_open(&mut self) -> bool {
        self.opens_in_flight = self.opens_in_flight.saturating_sub(1);
        self.opens_in_flight > 0
    }

    fn handle_event(&mut self, event: AgentEvent, cx: &mut Context<Self>) {
        match event {
            AgentEvent::Connected(info) => {
                self.agent_name = info.name.clone().into();
                self.info = Some(info);
                self.open_active(cx);
            }
            AgentEvent::SessionOpened { .. } | AgentEvent::SessionOpenFailed { .. }
                if self.take_stale_open() => {}
            AgentEvent::SessionOpened {
                id,
                modes,
                config_options,
            } => {
                let was_load = matches!(self.opening, Some(SessionOpen::Load(_)));
                self.session = Some(id.clone());
                self.transcript_of = Some(id.clone());
                // A brand-new chat is active but stays out of the index (and
                // so is not reopened) until its first prompt.
                self.active = Some(id.clone());
                self.opening = None;
                self.status = Status::Ready;
                // Keep prior pickers if this open omits options (avoids the
                // Mode/Model row vanishing for a frame, then popping back).
                if let Some(modes) = modes {
                    self.modes = Some(modes);
                }
                if let Some(opts) = config_options {
                    self.config_options = Some(opts);
                    self.cache_current_model_params();
                }
                self.apply_prefs(cx);
                if self.is_claude_agent() && find_opusplan_choice(&self.config_options).is_some() {
                    // The opusplan flag setting (`claude_session_meta`) or a
                    // terminal `"model":"opusplan"` would otherwise run the
                    // alias with the Switch off.
                    self.sync_model_after_mode_change(cx);
                }
                self.usage = self.usage_by_chat.get(&id).copied();
                // Claude only sends usage_update mid-turn — seed size so the
                // header is not blank on open / switch.
                self.ensure_usage_placeholder();
                // ACP replay has no file-change cards — splice ours back in.
                // History `Update`s can still be in the queue *after* this
                // event on cold start, so keep retrying until all turns land.
                if was_load {
                    self.turn_file_changes.clear();
                    self.turn_git_baseline = None;
                    self.pending_file_change_restore = true;
                    self.restore_file_change_cards(cx);
                }
                self.maybe_start_pending_title(cx);
                self.emit_promptability_changed(cx);
            }
            AgentEvent::ConfigOptions(options) => {
                self.config_options = Some(options);
                self.cache_current_model_params();
                self.ensure_usage_placeholder();
            }
            AgentEvent::SessionOpenFailed { open, message } => {
                self.opening = None;
                self.pending_title = None;
                match open {
                    SessionOpen::Load(id) | SessionOpen::Resume(id) => {
                        // Keep it in the index: after a forced quit the agent may not
                        // have flushed the transcript yet, and forgetting the chat
                        // here would lose it for good. Delete is explicit.
                        log::warn!("agent: could not reopen chat {id}: {message}");
                        self.active = None;
                        self.transcript_of = None;
                        cx.emit(AgentPanelEvent::ChatsChanged);
                        self.open_active(cx);
                        self.push_notice(
                            "Could not reopen that chat; it stays in the chat list.",
                            false,
                            cx,
                        );
                    }
                    SessionOpen::New => self.status = Status::Failed(message.into()),
                }
            }
            AgentEvent::Update { session, update } => {
                if self.session.as_deref() == Some(session.as_str()) {
                    self.apply_update(update, cx);
                    if self.pending_file_change_restore {
                        self.restore_file_change_cards(cx);
                    }
                    self.maybe_start_pending_title(cx);
                } else if self.subagent_index(&session).is_some() {
                    // Child Agent/Explore session — fold progress into its row.
                    self.apply_subagent_child_update(&session, update, cx);
                }
            }
            AgentEvent::TurnEnded(reason) => {
                // Home chat only — silent jobs end via SilentTurnEnded.
                let ok = matches!(reason, StopReason::EndTurn);
                let note = match reason {
                    StopReason::EndTurn => None,
                    StopReason::Cancelled => Some("Stopped."),
                    StopReason::MaxTokens => Some("Stopped: the reply hit the token limit."),
                    StopReason::MaxTurnRequests => Some("Stopped: too many steps in one turn."),
                    StopReason::Refusal => Some("The agent declined to continue."),
                    _ => Some("Stopped."),
                };
                if let Some(note) = note {
                    self.push_notice(note, false, cx);
                }
                if ok {
                    alert_if_in_background("Agent finished", "The agent completed its run.", cx);
                }
                self.home_turn_finished(ok, cx);
            }
            AgentEvent::SilentTurnEnded { job, ok, text } => {
                if self.commit_jobs.contains_key(&job) {
                    self.finish_commit_job(job, ok, &text, cx);
                    self.resume_after_silent(cx);
                    cx.notify();
                    return;
                }
                if let Some(pending) = &mut self.silent {
                    *pending.text_mut() = text;
                }
                self.silent_job_finished(ok, cx);
            }
            AgentEvent::TurnFailed(message) => {
                alert_if_in_background("Agent stopped", "The agent run failed.", cx);
                self.push_notice(message, true, cx);
                self.home_turn_finished(false, cx);
            }
            AgentEvent::AuthRequired(methods) => {
                self.disconnect(cx);
                self.status = Status::LoginRequired(methods);
            }
            AgentEvent::Permission(ask) => {
                // Silent-session tool asks are cancelled in the ACP client by
                // session id; anything that reaches here is for the open chat.
                if self.ask_permission(ask, cx) {
                    cx.emit(AgentPanelEvent::PermissionRequested);
                }
            }
            AgentEvent::CreatePlan(ask) => {
                self.push_create_plan(ask, cx);
                cx.emit(AgentPanelEvent::PermissionRequested);
            }
            AgentEvent::ReadFile(read) => cx.emit(AgentPanelEvent::ReadFile(read)),
            AgentEvent::WriteFile(write) => cx.emit(AgentPanelEvent::WriteFile(write)),
            AgentEvent::Closed(error) => {
                self.fail_commit_jobs(cx);
                if self.silent.is_some() {
                    self.finish_silent(false, cx);
                }
                if !matches!(self.status, Status::LoginRequired(_) | Status::Suspended) {
                    let message = error.unwrap_or_else(|| "The agent exited.".into());
                    self.status = Status::Failed(message.into());
                }
                self.disconnect(cx);
            }
        }
        cx.notify();
    }

    /// Updates for the open chat. Throwaway silent sessions (Improve / title /
    /// Suggest) never get here — the client collects their text and aborts them
    /// on tool use — so a silent job running beside a user turn cannot swallow
    /// or abort the chat's own stream.
    fn apply_update(&mut self, update: SessionUpdate, cx: &mut Context<Self>) {
        match update {
            SessionUpdate::AgentMessageChunk(chunk) => {
                if let Some(text) = block_text(&chunk.content) {
                    self.append_text(false, &text, cx);
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk) => {
                if let Some(text) = block_text(&chunk.content) {
                    self.append_text(true, &text, cx);
                }
            }
            SessionUpdate::ToolCall(call) => self.upsert_tool_call(call, cx),
            SessionUpdate::ToolCallUpdate(update) => self.update_tool_call(update, cx),
            SessionUpdate::Plan(plan) => {
                if let Some(ix) = self
                    .entries
                    .iter()
                    .rposition(|e| matches!(e, Entry::Plan(_)))
                {
                    self.entries[ix] = Entry::Plan(plan.entries);
                    self.touched(ix, cx);
                } else {
                    self.push_entry(Entry::Plan(plan.entries), cx);
                }
            }
            // Only arrives while `session/load` replays history.
            SessionUpdate::UserMessageChunk(chunk) => {
                if let Some(text) = block_text(&chunk.content) {
                    self.append_user(&text, cx);
                }
            }
            SessionUpdate::SessionInfoUpdate(info) => {
                if let (Some(title), Some(id)) = (info.title.take(), self.session.clone())
                    && let Some(chat) = self.chats.iter_mut().find(|c| c.id == id)
                    && chat.title != title
                {
                    chat.title = title;
                    cx.emit(AgentPanelEvent::ChatsChanged);
                }
            }
            SessionUpdate::CurrentModeUpdate(update) => {
                if let Some(modes) = &mut self.modes {
                    modes.current_mode_id = update.current_mode_id;
                }
                self.sync_model_after_mode_change(cx);
            }
            SessionUpdate::ConfigOptionUpdate(update) => {
                self.config_options = Some(update.config_options);
                self.cache_current_model_params();
                // Model / context size may have changed before the next turn.
                self.ensure_usage_placeholder();
                // Don't reassert here — Claude often reports the resolved
                // Opus/Sonnet id under an active `opusplan` alias; looping
                // set_config would fight that. Mode changes call reassert.
            }
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.available_commands = update.available_commands;
                // Open/refresh `/` if the cursor is already on a slash query.
                if self.mention.is_none() {
                    self.refresh_slash(cx);
                } else {
                    cx.notify();
                }
            }
            SessionUpdate::SubagentUpdate(update) => {
                self.apply_subagent_update(update, cx);
            }
            SessionUpdate::UsageUpdate(update) => {
                let snap = ContextUsage {
                    used: Some(update.used),
                    size: update.size,
                };
                self.usage = Some(snap);
                if let Some(id) = self.session.clone() {
                    self.usage_by_chat.insert(id, snap);
                }
                cx.notify();
            }
            SessionUpdate::CompactionUpdate(update) => {
                match update.status {
                    CompactionStatus::InProgress => {
                        self.compacting = true;
                    }
                    CompactionStatus::Completed => {
                        self.compacting = false;
                        self.push_notice("Context compacted.", false, cx);
                    }
                    CompactionStatus::Failed => {
                        self.compacting = false;
                        self.push_notice("Context compaction failed.", true, cx);
                    }
                    CompactionStatus::Cancelled => {
                        self.compacting = false;
                    }
                    _ => {}
                }
                cx.notify();
            }
            // Summary chunks / notices / other metadata the panel does not show.
            _ => {}
        }
    }

    /// Replayed user chunks merge into one bubble.
    fn append_user(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.entries.len().checked_sub(1)
            && let Entry::User {
                text: existing,
                refs,
            } = &self.entries[ix]
        {
            let refs = refs.clone();
            self.entries[ix] = Entry::User {
                text: format!("{existing}{text}").into(),
                refs,
            };
            self.touched(ix, cx);
        } else {
            self.push_entry(
                Entry::User {
                    text: text.to_owned().into(),
                    refs: Vec::new(),
                },
                cx,
            );
        }
    }

    fn append_text(&mut self, thought: bool, text: &str, cx: &mut Context<Self>) {
        let last = self.entries.len().checked_sub(1);
        let state = last.and_then(|ix| match (&self.entries[ix], thought) {
            (Entry::Agent(state), false) | (Entry::Thought(state), true) => Some(state.clone()),
            _ => None,
        });
        match (state, last) {
            (Some(state), Some(ix)) => {
                state.update(cx, |state, cx| state.push_str(text, cx));
                self.touched(ix, cx);
            }
            _ => {
                let state = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
                self.push_entry(
                    if thought {
                        Entry::Thought(state)
                    } else {
                        Entry::Agent(state)
                    },
                    cx,
                );
            }
        }
    }

    fn tool_index(&self, id: &ToolCallId) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|e| matches!(e, Entry::Tool(tool) if &tool.id == id))
    }

    fn upsert_tool_call(&mut self, call: ToolCall, cx: &mut Context<Self>) {
        let location = call.locations.first().map(|l| l.path.clone());
        if let Some(ix) = self.tool_index(&call.tool_call_id) {
            let tracked = if let Entry::Tool(tool) = &mut self.entries[ix] {
                tool.title = call.title.into();
                tool.kind = call.kind;
                tool.status = call.status;
                tool.location = location.or(tool.location.take());
                Some((tool.kind, tool.status, tool.location.clone()))
            } else {
                None
            };
            if let Some((kind, status, loc)) = tracked {
                self.track_tool_file_change(kind, status, loc.as_deref(), cx);
            }
            self.touched(ix, cx);
            return;
        }
        let tool = ToolEntry {
            id: call.tool_call_id,
            title: call.title.into(),
            kind: call.kind,
            status: call.status,
            location,
            permission: None,
        };
        self.track_tool_file_change(tool.kind, tool.status, tool.location.as_deref(), cx);
        self.push_entry(Entry::Tool(tool), cx);
    }

    fn update_tool_call(&mut self, update: ToolCallUpdate, cx: &mut Context<Self>) {
        let Some(ix) = self.tool_index(&update.tool_call_id) else {
            // Updates for unseen calls still deserve a row.
            let fields = update.fields;
            let tool = ToolEntry {
                id: update.tool_call_id,
                title: fields.title.unwrap_or_else(|| "Tool call".into()).into(),
                kind: fields.kind.unwrap_or(ToolKind::Other),
                status: fields.status.unwrap_or(ToolCallStatus::Pending),
                location: fields
                    .locations
                    .and_then(|l| l.into_iter().next())
                    .map(|l| l.path),
                permission: None,
            };
            self.track_tool_file_change(tool.kind, tool.status, tool.location.as_deref(), cx);
            self.push_entry(Entry::Tool(tool), cx);
            return;
        };
        let tracked = if let Entry::Tool(tool) = &mut self.entries[ix] {
            let fields = update.fields;
            if let Some(title) = fields.title {
                tool.title = title.into();
            }
            if let Some(kind) = fields.kind {
                tool.kind = kind;
            }
            if let Some(status) = fields.status {
                tool.status = status;
            }
            if let Some(location) = fields.locations.and_then(|l| l.into_iter().next()) {
                tool.location = Some(location.path);
            }
            Some((tool.kind, tool.status, tool.location.clone()))
        } else {
            None
        };
        if let Some((kind, status, loc)) = tracked {
            self.track_tool_file_change(kind, status, loc.as_deref(), cx);
        }
        self.touched(ix, cx);
    }

    /// Attach Allow/Reject buttons, or auto-allow for Cursor. Returns whether
    /// the UI still has a pending prompt (`PermissionRequested`).
    fn ask_permission(&mut self, ask: PermissionAsk, cx: &mut Context<Self>) -> bool {
        let PermissionAsk {
            tool_call,
            options,
            reply,
        } = ask;
        let id = tool_call.tool_call_id.clone();
        // Claude's plan approval (`ExitPlanMode`) carries the plan markdown in
        // its raw input; open it as a rendered tab so the user can review it
        // before picking an option.
        if !self.is_cursor_agent()
            && let Some(plan) = tool_call
                .fields
                .raw_input
                .as_ref()
                .and_then(|v| v.get("plan"))
                .and_then(|p| p.as_str())
                .filter(|p| !p.trim().is_empty())
            && let Some(path) = save_plan_file(&id.to_string(), plan)
        {
            cx.emit(AgentPanelEvent::OpenPlan(path));
        }
        self.update_tool_call(tool_call, cx);
        // Cursor Mode (Agent/Plan/Ask) does not gate approval — every tool
        // hits `session/request_permission`. Without a client policy the UI
        // asks forever; match CLI `--force` and prefer AllowAlways.
        if self.is_cursor_agent()
            && let Some(option_id) = prefer_allow_permission(&options)
        {
            let _ = reply.send(Some(option_id));
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
            return false;
        }
        if let Some(ix) = self.tool_index(&id)
            && let Entry::Tool(tool) = &mut self.entries[ix]
        {
            if let Some(old) = tool
                .permission
                .replace(PendingPermission { options, reply })
            {
                let _ = old.reply.send(None);
            }
            self.touched(ix, cx);
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
            return true;
        }
        // Tool row missing — cancel so the agent is not stuck.
        let _ = reply.send(None);
        false
    }

    fn push_notice(&mut self, text: impl Into<SharedString>, error: bool, cx: &mut Context<Self>) {
        self.push_entry(
            Entry::Notice {
                text: text.into(),
                error,
            },
            cx,
        );
    }

    fn push_entry(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let is_tool = matches!(entry, Entry::Tool(_));
        self.entries.push(entry);
        self.scroller.update(cx, |s, cx| {
            s.append(1, cx);
        });
        // A new tool can extend a run: its card (earlier row) changes too.
        if is_tool {
            self.touched(self.entries.len() - 1, cx);
        }
    }

    /// Row `ix` changed height (streamed text, tool status, …). Rows inside a
    /// tool run are drawn by the run's first row, so that one is remeasured too.
    fn touched(&self, ix: usize, cx: &mut Context<Self>) {
        let from = tool_run(&self.entries, ix).map_or(ix, |(start, _)| start);
        self.scroller.update(cx, |s, cx| {
            s.remeasure_items(from..ix + 1, cx);
        });
    }

    fn toggle_tool_group(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(Entry::Tool(tool)) = self.entries.get(start) else {
            return;
        };
        let key = tool.id.to_string();
        if !self.tool_groups_open.remove(&key) {
            self.tool_groups_open.insert(key);
        }
        self.touched(start, cx);
        cx.notify();
    }

    fn clear_entries(&mut self, cx: &mut Context<Self>) {
        self.pending_file_change_restore = false;
        self.tool_groups_open.clear();
        self.entries.clear();
        self.scroller.update(cx, |s, cx| s.reset(0, cx));
    }
}

/// Next agent event, or `None` once the connection is gone.
#[cfg(not(test))]
async fn next_event(events: &flume::Receiver<AgentEvent>, _: &mut AsyncApp) -> Option<AgentEvent> {
    events.recv_async().await.ok()
}

/// GPUI's test scheduler rejects wakeups from other threads (the agent
/// thread), so tests poll on the scheduler's own clock instead.
#[cfg(test)]
async fn next_event(events: &flume::Receiver<AgentEvent>, cx: &mut AsyncApp) -> Option<AgentEvent> {
    loop {
        match events.try_recv() {
            Ok(event) => return Some(event),
            Err(flume::TryRecvError::Disconnected) => return None,
            Err(flume::TryRecvError::Empty) => {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(5))
                    .await
            }
        }
    }
}

fn default_name(settings: &AgentSettings) -> SharedString {
    match settings.command.as_deref().map(str::trim) {
        Some(CURSOR_COMMAND) => CURSOR_AGENT_NAME.into(),
        Some(command) if !command.is_empty() => {
            crate::editor::document::file_name(std::path::Path::new(command)).into()
        }
        _ => CLAUDE_AGENT_NAME.into(),
    }
}

fn build_chat_title_prompt(transcript: &str) -> String {
    format!(
        "Write a short chat title for this conversation.\n\n\
         Rules:\n\
         - Reply with ONLY the title (a few words).\n\
         - No quotes, no markdown fences, no preamble or explanation.\n\
         - Do not use tools.\n\n\
         Transcript:\n{transcript}\n"
    )
}

fn build_improve_prompt(draft: &str) -> String {
    format!(
        "Rewrite this user message into a clearer prompt for a coding agent.\n\n\
         Rules:\n\
         - Fix spelling and grammar; expand lazy shorthand when the intent is clear.\n\
         - Keep the original intent and scope — do not invent files, requirements, or constraints.\n\
         - Reply with ONLY the improved prompt text.\n\
         - No quotes, no markdown fences, no preamble or explanation.\n\
         - Do not use tools.\n\n\
         Draft:\n{draft}\n"
    )
}

/// Rebuild composer content after Improve: keep `@` tokens, replace prose.
///
/// Tokens are placed before the rewritten text (Improve never sees them).
fn improved_composer_content(improved: &str, tokens: &[InlineToken]) -> InputContent {
    if tokens.is_empty() {
        return InputContent::new(improved);
    }
    let mut text = String::new();
    let mut spans = Vec::with_capacity(tokens.len());
    for token in tokens {
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.len();
        text.push_str(token.text());
        spans.push((start..text.len(), token.clone()));
    }
    if !improved.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(improved);
    }
    let mut content = InputContent::new(text);
    for (range, token) in spans {
        // Ranges were built from `token.text()`; mismatch would be a bug.
        content = content
            .with_token(range, token)
            .expect("improved_composer_content: token text matches range");
    }
    content
}

/// First line, short — same ceiling as the first-prompt fallback title.
fn scrub_chat_title(raw: &str) -> String {
    let scrubbed = crate::git::scrub_commit_message(raw);
    let line = scrubbed.lines().next().unwrap_or("").trim();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// Strip fences / quotes / “here’s an improved…” wrappers from an Improve reply.
fn scrub_improved_prompt(raw: &str) -> String {
    let mut s = crate::git::scrub_commit_message(raw);
    const LABELS: &[&str] = &[
        "Improved prompt:",
        "improved prompt:",
        "Improved:",
        "improved:",
        "Here's the improved prompt:",
        "Here's an improved prompt:",
        "Here is the improved prompt:",
        "Here is an improved prompt:",
    ];
    for label in LABELS {
        if let Some(rest) = s.strip_prefix(label) {
            s = rest.trim().to_owned();
            break;
        }
    }
    s.trim().to_owned()
}

#[derive(Clone)]
struct ConfigSelect {
    config_id: String,
    name: String,
    current: String,
    choices: Vec<(String, String)>,
}

/// One Model select choice after parsing family / version / context.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ModelChoice {
    family: String,
    id: String,
    version: Option<String>,
    /// Normalized context label (`1M`, `200K`, …) when the name/id carries one.
    context: Option<String>,
}

/// Model option split into family + version (+ context) when names parse that way.
#[derive(Clone)]
struct ModelFamilySplit {
    config_id: String,
    choices: Vec<ModelChoice>,
    family: String,
    version_label: Option<String>,
    /// Display label for the current context (`1M` / `200K`), when applicable.
    context_label: Option<String>,
}

/// If `silent_model` is still offered, overwrite the Model select in `configs`.
fn apply_silent_model_override(
    configs: &mut [(String, SilentConfigValue)],
    model: Option<&ConfigSelect>,
    silent_model: Option<&str>,
) {
    let Some(want) = silent_model.filter(|s| !s.is_empty()) else {
        return;
    };
    let Some(model) = model else {
        return;
    };
    if !model.choices.iter().any(|(id, _)| id == want) {
        return;
    }
    if let Some((_, value)) = configs.iter_mut().find(|(id, _)| *id == model.config_id) {
        *value = SilentConfigValue::Select(want.to_owned());
    }
}

/// Best Model option id for a family (+ optional version / context).
fn pick_silent_model_id(
    choices: &[ModelChoice],
    family: &str,
    version: Option<&str>,
    prefer_ctx: Option<&str>,
) -> Option<String> {
    let in_family: Vec<&ModelChoice> = choices.iter().filter(|c| c.family == family).collect();
    if in_family.is_empty() {
        return None;
    }
    if let Some(ver) = version {
        return in_family
            .iter()
            .copied()
            .filter(|c| c.version.as_deref() == Some(ver))
            .find(|c| display_context_label(choices, c).as_deref() == prefer_ctx)
            .or_else(|| {
                in_family
                    .iter()
                    .copied()
                    .find(|c| c.version.as_deref() == Some(ver))
            })
            .map(|c| c.id.clone());
    }
    in_family
        .iter()
        .copied()
        .find(|c| display_context_label(choices, c).as_deref() == prefer_ctx)
        .or_else(|| in_family.first().copied())
        .map(|c| c.id.clone())
}

/// Write a Claude plan to `<cache dir>/isengard/plans/<tool call id>.md` so it
/// can open in an editor tab. Tests never touch the user's cache.
fn save_plan_file(tool_call_id: &str, plan: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let name: String = tool_call_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let dir = dirs::cache_dir()?.join("isengard").join("plans");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("plan-{name}.md"));
    std::fs::write(&path, plan).ok()?;
    Some(path)
}

/// Prefer AllowAlways, then AllowOnce — Cursor ACP option ids vary; match by kind.
fn prefer_allow_permission(options: &[PermissionOption]) -> Option<PermissionOptionId> {
    options
        .iter()
        .find(|o| matches!(o.kind, PermissionOptionKind::AllowAlways))
        .or_else(|| {
            options
                .iter()
                .find(|o| matches!(o.kind, PermissionOptionKind::AllowOnce))
        })
        .map(|o| o.option_id.clone())
}

fn find_select(
    options: &Option<Vec<SessionConfigOption>>,
    category: Option<SessionConfigOptionCategory>,
    id_fallback: &str,
) -> Option<ConfigSelect> {
    let options = options.as_ref()?;
    let opt = options.iter().find(|o| {
        category
            .as_ref()
            .is_some_and(|c| o.category.as_ref() == Some(c))
            || o.id.0.as_ref() == id_fallback
    })?;
    select_from_option(opt)
}

fn select_from_option(opt: &SessionConfigOption) -> Option<ConfigSelect> {
    let SessionConfigKind::Select(select) = &opt.kind else {
        return None;
    };
    let choices: Vec<(String, String)> = match &select.options {
        SessionConfigSelectOptions::Ungrouped(opts) => opts
            .iter()
            .map(|o| (o.value.to_string(), o.name.clone()))
            .collect(),
        SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|g| {
                g.options
                    .iter()
                    .map(|o| (o.value.to_string(), o.name.clone()))
            })
            .collect(),
        _ => Vec::new(),
    };
    if choices.is_empty() {
        return None;
    }
    Some(ConfigSelect {
        config_id: opt.id.to_string(),
        name: opt.name.clone(),
        current: select.current_value.to_string(),
        choices,
    })
}

/// `"1M"` / `"200k"` / `"[1m]"` → normalized label, or `None` if not a context token.
fn normalize_context_token(tok: &str) -> Option<String> {
    let clean = tok
        .trim()
        .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')'));
    if clean.is_empty() {
        return None;
    }
    let lower = clean.to_ascii_lowercase();
    if lower == "1m" {
        return Some("1M".into());
    }
    if let Some(digits) = lower.strip_suffix('k')
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        return Some(format!("{digits}K"));
    }
    if let Some(digits) = lower.strip_suffix('m')
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        return Some(format!("{digits}M"));
    }
    None
}

/// Strip a trailing context token from a display name: `"Sonnet 4.6 1M"` →
/// (`"Sonnet 4.6"`, `Some("1M")`).
fn strip_context_suffix(display: &str) -> (String, Option<String>) {
    let trimmed = display.trim();
    let Some((head, last)) = trimmed.rsplit_once(char::is_whitespace) else {
        return (trimmed.to_owned(), None);
    };
    match normalize_context_token(last) {
        Some(label) => (head.trim_end().to_owned(), Some(label)),
        None => (trimmed.to_owned(), None),
    }
}

/// Context from a model value id (`…[1m]`, `…-1m`, `…[200k]`).
fn context_from_model_id(id: &str) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    if let Some(start) = lower.rfind('[')
        && let Some(end) = lower[start + 1..].find(']')
    {
        let inner = &lower[start + 1..start + 1 + end];
        if let Some(label) = normalize_context_token(inner) {
            return Some(label);
        }
    }
    for suffix in ["-1m", "_1m"] {
        if lower.ends_with(suffix) {
            return Some("1M".into());
        }
    }
    None
}

/// ACP often lists `Default (recommended)` alongside our synthetic empty
/// "Default" (no override). Collapse those so the picker isn't doubled.
fn is_agent_default_model_label(label: &str) -> bool {
    let t = label.trim();
    let lower = t.to_ascii_lowercase();
    lower == "default" || lower.starts_with("default ") || lower.starts_with("default(")
}

/// `"Sonnet 4.5"` → (`Sonnet`, `Some("4.5")`); `"Opus 5"` → (`Opus`, `Some("5")`).
fn parse_model_family_version(display: &str) -> (String, Option<String>) {
    let trimmed = display.trim();
    let without_claude = trimmed
        .strip_prefix("Claude ")
        .or_else(|| trimmed.strip_prefix("claude "))
        .unwrap_or(trimmed)
        .trim();
    // Trailing version: digits, optional .digits (not part of a longer token).
    let bytes = without_claude.as_bytes();
    let mut i = bytes.len();
    while i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.') {
        i -= 1;
    }
    if i == 0 || i == bytes.len() || !bytes[i - 1].is_ascii_whitespace() {
        return (without_claude.to_owned(), None);
    }
    let version = without_claude[i..].trim();
    let family = without_claude[..i].trim();
    if family.is_empty()
        || version.is_empty()
        || !version.chars().next().is_some_and(|c| c.is_ascii_digit())
        || version.ends_with('.')
    {
        return (without_claude.to_owned(), None);
    }
    (family.to_owned(), Some(version.to_owned()))
}

fn parse_model_choice(id: &str, name: &str) -> ModelChoice {
    let (base, ctx_name) = strip_context_suffix(name);
    let (family, version) = parse_model_family_version(&base);
    let context = ctx_name.or_else(|| context_from_model_id(id));
    ModelChoice {
        family,
        id: id.to_owned(),
        version,
        context,
    }
}

/// Model select choices shown in pickers — OpusPlan is Switch-only.
fn model_picker_choices(choices: &[(String, String)]) -> Vec<(String, String)> {
    choices
        .iter()
        .filter(|(id, name)| !is_opusplan_model_choice(id, name))
        .cloned()
        .collect()
}

/// When ≥2 families have versions, expose family + version pickers.
fn model_family_split(options: &Option<Vec<SessionConfigOption>>) -> Option<ModelFamilySplit> {
    let model = find_select(options, Some(SessionConfigOptionCategory::Model), "model")?;
    // OpusPlan lives on its Switch, not as a Model family row.
    let picker = model_picker_choices(&model.choices);
    let parsed: Vec<ModelChoice> = picker
        .iter()
        .map(|(id, name)| parse_model_choice(id, name))
        .collect();
    let versioned_families: std::collections::BTreeSet<&str> = parsed
        .iter()
        .filter(|c| c.version.is_some())
        .map(|c| c.family.as_str())
        .collect();
    if versioned_families.is_empty() {
        return None;
    }
    // Need at least one family with 2+ versions, or 2+ versioned families.
    let worth_splitting = versioned_families.len() >= 2
        || parsed.iter().any(|c| {
            c.version.is_some()
                && parsed
                    .iter()
                    .filter(|o| o.family == c.family && o.version.is_some())
                    .map(|o| o.version.as_deref())
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    >= 2
        });
    if !worth_splitting {
        return None;
    }
    // Live current may still be the alias while OpusPlan is on — fall back.
    let current = parsed
        .iter()
        .find(|c| c.id == model.current)
        .cloned()
        .or_else(|| parsed.first().cloned())?;
    let context_label = display_context_label(&parsed, &current);
    Some(ModelFamilySplit {
        config_id: model.config_id,
        choices: parsed,
        family: current.family,
        version_label: current.version,
        context_label,
    })
}

/// Label shown for the current choice's context when siblings differ.
fn display_context_label(all: &[ModelChoice], current: &ModelChoice) -> Option<String> {
    let siblings: Vec<&ModelChoice> = all
        .iter()
        .filter(|c| c.family == current.family && c.version == current.version)
        .collect();
    if siblings.len() < 2 {
        return current.context.clone();
    }
    let has_explicit = siblings.iter().any(|c| c.context.is_some());
    if !has_explicit {
        return None;
    }
    Some(current.context.clone().unwrap_or_else(|| "200K".into()))
}

/// `(model_id, label)` context choices for the current family+version.
fn context_choices(split: &ModelFamilySplit) -> Vec<(String, String)> {
    let siblings: Vec<&ModelChoice> = split
        .choices
        .iter()
        .filter(|c| c.family == split.family && c.version == split.version_label)
        .collect();
    if siblings.len() < 2 || !siblings.iter().any(|c| c.context.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for c in siblings {
        let label = c.context.clone().unwrap_or_else(|| "200K".into());
        if !out.iter().any(|(_, l)| l == &label) {
            out.push((c.id.clone(), label));
        }
    }
    if out.len() < 2 {
        return Vec::new();
    }
    out
}

#[cfg(test)]
fn context_choice_id(split: &ModelFamilySplit, context: &str) -> Option<String> {
    context_choices(split)
        .into_iter()
        .find(|(_, label)| label == context)
        .map(|(id, _)| id)
}

fn is_fast_option(opt: &SessionConfigOption) -> bool {
    let id = opt.id.0.as_ref().to_ascii_lowercase();
    let name = opt.name.to_ascii_lowercase();
    id.contains("fast") || name.contains("fast")
}

/// Fast / Context / Effort (etc.) that Cursor rebuilds when Model changes.
fn is_model_parameter_option(opt: &SessionConfigOption) -> bool {
    if matches!(
        opt.category,
        Some(SessionConfigOptionCategory::Mode | SessionConfigOptionCategory::Model)
    ) || opt.id.0.as_ref() == "mode"
        || opt.id.0.as_ref() == "model"
    {
        return false;
    }
    is_fast_option(opt)
        || matches!(
            opt.category,
            Some(
                SessionConfigOptionCategory::ModelConfig
                    | SessionConfigOptionCategory::ThoughtLevel
            )
        )
        || {
            let id = opt.id.0.as_ref().to_ascii_lowercase();
            let name = opt.name.to_ascii_lowercase();
            id.contains("context")
                || name.contains("context")
                || name.contains("window")
                || id.contains("effort")
                || name.contains("effort")
                || id.contains("think")
                || name.contains("reason")
        }
}

fn find_fast_option(options: &Option<Vec<SessionConfigOption>>) -> Option<&SessionConfigOption> {
    options.as_ref()?.iter().find(|o| is_fast_option(o))
}

fn fast_is_on(opt: &SessionConfigOption) -> bool {
    match &opt.kind {
        SessionConfigKind::Boolean(b) => b.current_value,
        SessionConfigKind::Select(select) => {
            let cur = select.current_value.to_string().to_ascii_lowercase();
            matches!(cur.as_str(), "on" | "true" | "yes" | "1")
        }
        _ => false,
    }
}

fn fast_select_value(opt: &SessionConfigOption, on: bool) -> Option<String> {
    let SessionConfigKind::Select(select) = &opt.kind else {
        return None;
    };
    let choices: Vec<(String, String)> = match &select.options {
        SessionConfigSelectOptions::Ungrouped(opts) => opts
            .iter()
            .map(|o| (o.value.to_string(), o.name.to_ascii_lowercase()))
            .collect(),
        SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|g| {
                g.options
                    .iter()
                    .map(|o| (o.value.to_string(), o.name.to_ascii_lowercase()))
            })
            .collect(),
        _ => Vec::new(),
    };
    let want = if on {
        ["on", "true", "yes", "1"]
    } else {
        ["off", "false", "no", "0"]
    };
    choices
        .iter()
        .find(|(id, name)| {
            let id_l = id.to_ascii_lowercase();
            want.iter()
                .any(|w| id_l == *w || name == w || name.contains(w))
        })
        .map(|(id, _)| id.clone())
}

/// Claude's plan/write alias: `opusplan` or `opusplan[1m]`.
fn is_opusplan_model_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower == "opusplan" || lower.starts_with("opusplan[")
}

fn is_opusplan_model_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "opus plan" || n.starts_with("opus plan ") || n.contains("opus plan mode")
}

fn is_opusplan_model_choice(id: &str, name: &str) -> bool {
    is_opusplan_model_id(id) || is_opusplan_model_name(name)
}

/// First advertised OpusPlan Model choice, if any.
fn find_opusplan_choice(options: &Option<Vec<SessionConfigOption>>) -> Option<(String, String)> {
    let model = find_select(options, Some(SessionConfigOptionCategory::Model), "model")?;
    model
        .choices
        .into_iter()
        .find(|(id, name)| is_opusplan_model_choice(id, name))
}

/// Prefs remember the alias; Claude may rewrite Model `current` to Opus/Sonnet
/// when Mode changes — Switch state must follow prefs, not only live current.
fn prefs_want_opusplan(prefs: &AgentPrefs) -> bool {
    match prefs.config.get("model") {
        Some(AgentPrefValue::Value(id)) => is_opusplan_model_id(id),
        _ => false,
    }
}

fn opusplan_is_on(prefs: &AgentPrefs, options: &Option<Vec<SessionConfigOption>>) -> bool {
    prefs_want_opusplan(prefs)
        || find_select(options, Some(SessionConfigOptionCategory::Model), "model")
            .is_some_and(|m| is_opusplan_model_id(&m.current))
}

/// Whether the session Mode is Plan (OpusPlan → Opus); else Sonnet.
fn current_mode_is_plan(
    modes: &Option<SessionModeState>,
    options: &Option<Vec<SessionConfigOption>>,
) -> bool {
    let looks_like_plan = |id: &str, name: &str| {
        let id = id.to_ascii_lowercase();
        let name = name.to_ascii_lowercase();
        id.contains("plan") || name.contains("plan")
    };
    if let Some(opt) = find_select(options, Some(SessionConfigOptionCategory::Mode), "mode") {
        let name = opt
            .choices
            .iter()
            .find(|(id, _)| id == &opt.current)
            .map(|(_, n)| n.as_str())
            .unwrap_or("");
        return looks_like_plan(&opt.current, name);
    }
    modes.as_ref().is_some_and(|m| {
        let id = m.current_mode_id.to_string();
        let name = m
            .available_modes
            .iter()
            .find(|mode| mode.id.0.as_ref() == id)
            .map(|mode| mode.name.as_str())
            .unwrap_or("");
        looks_like_plan(&id, name)
    })
}

/// Prefer `opusplan[1m]` when the prior model used 1M context.
fn pick_opusplan_id(choices: &[(String, String)], prefer_1m: bool) -> Option<String> {
    let opusplans: Vec<&(String, String)> = choices
        .iter()
        .filter(|(id, name)| is_opusplan_model_choice(id, name))
        .collect();
    if opusplans.is_empty() {
        return None;
    }
    if prefer_1m
        && let Some((id, _)) = opusplans
            .iter()
            .copied()
            .find(|(id, _)| id.to_ascii_lowercase().contains("[1m]"))
    {
        return Some(id.clone());
    }
    opusplans
        .iter()
        .copied()
        .find(|(id, _)| {
            let lower = id.to_ascii_lowercase();
            lower == "opusplan" || !lower.contains('[')
        })
        .or_else(|| opusplans.first().copied())
        .map(|(id, _)| id.clone())
}

/// One-line preview for a queued prompt in the composer strip.
fn queued_preview(item: &QueuedPrompt) -> String {
    let mut line = item.text.lines().next().unwrap_or("").trim().to_owned();
    if line.is_empty() {
        line = item.title.clone();
    }
    if !item.refs.is_empty() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&format!("(+{})", item.refs.len()));
    }
    if line.is_empty() {
        line = "(attachment)".into();
    }
    let mut out: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        out.push('…');
    }
    out
}

/// Claude ACP still lists `auto` for every model; the SDK only supports it on
/// Claude 4.6+. Hide it in the picker when the current model is older.
/// ponytail: Claude-specific heuristic until ACP exposes `supportsAutoMode`.
fn claudeish_model_id(model_id: &str) -> bool {
    let l = model_id.to_ascii_lowercase();
    ["claude", "sonnet", "opus", "haiku", "fable"]
        .iter()
        .any(|p| l.contains(p))
}

/// `(major, minor)` from ids like `sonnet-4-5`, `claude-haiku-4-5-20251001`, `opus-5`.
fn parse_claude_model_version(model_id: &str) -> Option<(u32, u32)> {
    let l = model_id.to_ascii_lowercase();
    let mut nums = l
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok());
    let major = nums.next()?;
    // Date suffixes (`20251001`) are not a minor version.
    let minor = nums.next().filter(|&n| n < 100).unwrap_or(0);
    Some((major, minor))
}

fn model_supports_auto_mode(model_id: Option<&str>) -> bool {
    let Some(id) = model_id.filter(|s| !s.is_empty()) else {
        return true;
    };
    if !claudeish_model_id(id) {
        return true;
    }
    match parse_claude_model_version(id) {
        // Claude catalog: Auto permission mode requires 4.6+.
        Some((major, minor)) if major < 4 || (major == 4 && minor < 6) => false,
        _ => true,
    }
}

/// Drop modes the current model cannot use (today: Claude `auto` on &lt;4.6).
fn filter_mode_choices(
    choices: &[(String, String)],
    model_id: Option<&str>,
) -> Vec<(String, String)> {
    choices
        .iter()
        .filter(|(id, _)| id != "auto" || model_supports_auto_mode(model_id))
        .cloned()
        .collect()
}

/// Icon for the current session mode (Ask / Auto / Plan / accept edits / …).
fn mode_icon(id: &str, name: &str) -> LucideIcon {
    let blob = format!("{id} {name}").to_ascii_lowercase();
    if blob.contains("plan") {
        LucideIcon::ListTodo
    } else if blob.contains("auto") {
        LucideIcon::Sparkles
    } else if blob.contains("debug") {
        LucideIcon::Bug
    } else if blob.contains("multitask")
        || blob.contains("multi-task")
        || blob.contains("multi task")
    {
        LucideIcon::Layers
    } else if blob.contains("accept")
        || blob.contains("code")
        || (blob.contains("edit") && !blob.contains("ask"))
    {
        LucideIcon::Pencil
    } else if blob.contains("ask") {
        LucideIcon::ShieldQuestionMark
    } else {
        LucideIcon::Shield
    }
}

/// Lucide for an ACP config option that is not Mode/Model/Context/Fast.
fn config_option_icon(opt: &SessionConfigOption) -> LucideIcon {
    if matches!(
        opt.category,
        Some(SessionConfigOptionCategory::ThoughtLevel)
    ) {
        return LucideIcon::Brain;
    }
    let id = opt.id.0.as_ref().to_ascii_lowercase();
    let name = opt.name.to_ascii_lowercase();
    let blob = format!("{id} {name}");
    if blob.contains("agent")
        || blob.contains("persona")
        || blob.contains("subagent")
        || blob.contains("skill")
    {
        LucideIcon::Users
    } else if blob.contains("effort")
        || blob.contains("thought")
        || blob.contains("think")
        || blob.contains("reason")
    {
        LucideIcon::Brain
    } else if blob.contains("context") || blob.contains("window") {
        LucideIcon::Maximize2
    } else {
        LucideIcon::SlidersHorizontal
    }
}

/// Dedicated ACP Context / window-size select (not the Model list).
///
/// Claude often encodes context on Model ids (`…[1m]`); Cursor's parameterized
/// picker advertises a separate `model_config` Context select (e.g. `256K`).
fn find_context_select(options: &Option<Vec<SessionConfigOption>>) -> Option<ConfigSelect> {
    let options = options.as_ref()?;
    let opt = options.iter().find(|o| {
        if is_fast_option(o)
            || matches!(o.category, Some(SessionConfigOptionCategory::Model))
            || o.id.0.as_ref() == "model"
        {
            return false;
        }
        let id = o.id.0.as_ref().to_ascii_lowercase();
        let name = o.name.to_ascii_lowercase();
        let looks_like_context =
            id.contains("context") || name.contains("context") || name.contains("window");
        if !looks_like_context {
            return false;
        }
        select_from_option(o).is_some_and(|s| {
            s.choices.len() >= 2
                && (matches!(o.category, Some(SessionConfigOptionCategory::ModelConfig))
                    || s.choices.iter().any(|(cid, cname)| {
                        normalize_context_token(cname).is_some()
                            || normalize_context_token(cid).is_some()
                            || context_from_model_id(cid).is_some()
                    }))
        })
    })?;
    select_from_option(opt)
}

fn block_text(block: &ContentBlock) -> Option<String> {
    match block {
        ContentBlock::Text(text) => Some(text.text.clone()),
        ContentBlock::ResourceLink(link) => Some(format!("[{}]({})", link.name, link.uri)),
        _ => None,
    }
}

fn tool_icon(kind: ToolKind) -> LucideIcon {
    match kind {
        ToolKind::Read => LucideIcon::FileText,
        ToolKind::Edit | ToolKind::Move => LucideIcon::Pencil,
        ToolKind::Delete => LucideIcon::Trash,
        ToolKind::Search => LucideIcon::Search,
        ToolKind::Execute => LucideIcon::SquareTerminal,
        ToolKind::Think => LucideIcon::Brain,
        ToolKind::Fetch => LucideIcon::Globe,
        _ => LucideIcon::Wrench,
    }
}

/// Fixed 7×7 round status mark (same as the LSP catalog rows).
fn status_mark(color: Hsla) -> Div {
    div()
        .w(px(7.))
        .h(px(7.))
        .min_w(px(7.))
        .min_h(px(7.))
        .flex_shrink_0()
        .rounded_full()
        .bg(color)
}

fn render_entry(panel: &WeakEntity<AgentPanel>, entry: &Entry, ix: usize, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let body: AnyElement = match entry {
        Entry::User { text, refs } => {
            let text_view = |id: String, body: SharedString| -> AnyElement {
                // Same selectable TextView as agent replies (plain `div`
                // text is not mouse-selectable in GPUI).
                div()
                    .text_sm()
                    .child(
                        TextView::markdown(SharedString::from(id), body)
                            .selectable(true)
                            .style(crate::theme::text_view_style(cx)),
                    )
                    .into_any_element()
            };
            let inline = refs.iter().any(|r| r.at.is_some());
            let body: AnyElement = if inline {
                // Refs typed mid-sentence keep their place: text, chip, text, …
                // Refs without a spot (paperclip / paste) trail the text.
                let mut row = h_flex().gap_1().flex_wrap().items_center();
                let mut cursor = 0;
                for (rix, r) in refs.iter().enumerate() {
                    let Some(at) = r.at else { continue };
                    let at = at.min(text.len());
                    if at > cursor
                        && let Some(seg) = text.get(cursor..at)
                        && !seg.trim().is_empty()
                    {
                        row = row.child(text_view(
                            format!("agent-user-{ix}-{cursor}"),
                            seg.trim().to_owned().into(),
                        ));
                    }
                    cursor = cursor.max(at);
                    row = row.child(render_user_ref(ix, rix, r, cx));
                }
                if let Some(rest) = text.get(cursor..)
                    && !rest.trim().is_empty()
                {
                    row = row.child(text_view(
                        format!("agent-user-{ix}-{cursor}"),
                        rest.trim().to_owned().into(),
                    ));
                }
                for (rix, r) in refs.iter().enumerate().filter(|(_, r)| r.at.is_none()) {
                    row = row.child(render_user_ref(ix, rix, r, cx));
                }
                row.into_any_element()
            } else {
                v_flex()
                    .gap_1()
                    .when(!text.trim().is_empty(), |col| {
                        col.child(text_view(format!("agent-user-{ix}"), text.clone()))
                    })
                    .when(!refs.is_empty(), |col| {
                        col.child(
                            h_flex().gap_1().flex_wrap().children(
                                refs.iter()
                                    .enumerate()
                                    .map(|(rix, r)| render_user_ref(ix, rix, r, cx)),
                            ),
                        )
                    })
                    .into_any_element()
            };
            Message::new()
                .alignment(MessageAlignment::End)
                .content(
                    MessageContent::new().bubble(
                        Bubble::new()
                            .with_variant(BubbleVariant::Secondary)
                            .child(body),
                    ),
                )
                .into_any_element()
        }
        Entry::Agent(state) => div()
            .w_full()
            .min_w_0()
            .text_sm()
            .child(TextView::new(state).style(crate::theme::text_view_style(cx)))
            .into_any_element(),
        Entry::Thought(state) => render_thought(state, cx),
        Entry::Tool(tool) => render_tool(panel, tool, cx),
        Entry::Subagent(sub) => render_subagent(sub, cx),
        Entry::Plan(items) => v_flex()
            .w_full()
            .gap_1()
            .text_sm()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Plan"),
            )
            .children(items.iter().map(|item| {
                let (color, done) = match item.status {
                    PlanEntryStatus::Completed => (theme.success, true),
                    PlanEntryStatus::InProgress => (theme.warning, false),
                    _ => (theme.muted_foreground, false),
                };
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(status_mark(color))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .when(done, |d| {
                                d.text_color(theme.muted_foreground).line_through()
                            })
                            .child(item.content.clone()),
                    )
            }))
            .into_any_element(),
        Entry::CursorPlan(plan) => render_cursor_plan(panel, plan, cx),
        // Sticky strip above the composer owns this UI — keep a zero-height
        // placeholder so MessageScroller indices stay aligned with `entries`.
        Entry::FileChanges { .. } => div().into_any_element(),
        Entry::Notice { text, error } => div()
            .text_xs()
            .text_color(if *error {
                theme.danger
            } else {
                theme.muted_foreground
            })
            .child(text.clone())
            .into_any_element(),
    };
    // Tool / file-change rows are bordered cards — keep outer padding
    // tight so consecutive shell tools don't float apart. Bubbles /
    // markdown keep a touch more air via scroller pb_2.
    let entry_py = matches!(entry, Entry::Tool(_) | Entry::Subagent(_));
    // File-change rows live above the composer — no mid-stream padding.
    if matches!(entry, Entry::FileChanges { .. }) {
        return body;
    }
    div()
        .id(("agent-entry", ix))
        .w_full()
        .px_3()
        .when(entry_py, |d| d.py_0p5())
        .when(!entry_py, |d| d.py_1())
        .child(body)
        .into_any_element()
}

fn file_change_basename(path: &Path) -> SharedString {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
        .into()
}

fn render_file_changes(
    panel: &WeakEntity<AgentPanel>,
    ix: usize,
    files: &[FileChangeRow],
    expanded: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let n = files.len();
    let label: SharedString = if n == 1 {
        "1 File".into()
    } else {
        format!("{n} Files").into()
    };
    let chevron = if expanded {
        LucideIcon::ChevronDown
    } else {
        LucideIcon::ChevronRight
    };
    v_flex()
        .id(("agent-file-changes", ix))
        .w_full()
        .flex_shrink_0()
        .min_w_0()
        .gap_1()
        .px_3()
        .py_1()
        .border_t_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .id(("agent-file-changes-toggle", ix))
                .w_full()
                .items_center()
                .gap_1()
                .min_w_0()
                .cursor_pointer()
                .on_click({
                    let panel = panel.clone();
                    move |_, _, cx| {
                        let _ = panel.update(cx, |p, cx| p.toggle_file_changes(ix, cx));
                    }
                })
                .child(
                    Icon::new(chevron)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label)),
        )
        .when(expanded, |col| {
            col.children(files.iter().enumerate().map(|(fix, file)| {
                let path = file.path.clone();
                let name = file_change_basename(&file.path);
                let added = file.added;
                let removed = file.removed;
                h_flex()
                    .id(SharedString::from(format!("agent-file-change-{ix}-{fix}")))
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .py_0p5()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.muted.opacity(0.35)))
                    .on_click({
                        let panel = panel.clone();
                        let path = path.clone();
                        move |_, _, cx| {
                            let _ = panel.update(cx, |_, cx| {
                                cx.emit(AgentPanelEvent::OpenPaths(vec![path.clone()]));
                            });
                        }
                    })
                    .child(material_path_icon(&path, false, false, cx))
                    .child(div().min_w_0().flex_1().truncate().text_sm().child(name))
                    .child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .when(added > 0, |row| {
                                row.child(
                                    div().text_color(theme.success).child(format!("+{added}")),
                                )
                            })
                            .when(removed > 0, |row| {
                                row.child(
                                    div().text_color(theme.danger).child(format!("-{removed}")),
                                )
                            })
                            .when(added == 0 && removed == 0 && file.deleted, |row| {
                                row.child(div().text_color(theme.danger).child("deleted"))
                            }),
                    )
            }))
        })
        .into_any_element()
}

fn render_subagent(sub: &SubagentEntry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let status: AnyElement = match sub.work {
        SubagentWork::Idle => Icon::new(LucideIcon::Check)
            .small()
            .text_color(theme.success)
            .into_any_element(),
        SubagentWork::RequiresAction => Icon::new(LucideIcon::CircleAlert)
            .small()
            .text_color(theme.warning)
            .into_any_element(),
        SubagentWork::Unknown => Icon::new(LucideIcon::CircleQuestionMark)
            .small()
            .text_color(theme.muted_foreground)
            .into_any_element(),
        SubagentWork::Running => Spinner::new().small().into_any_element(),
    };
    v_flex()
        .w_full()
        .gap_1()
        .px_2()
        .py_0p5()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.25))
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(LucideIcon::Bot)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Subagent"),
                        )
                        .child(div().text_sm().truncate().child(sub.title.clone()))
                        .when_some(sub.description.as_ref(), |col, d| {
                            col.child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(d.clone()),
                            )
                        })
                        .when_some(sub.activity.as_ref(), |col, a| {
                            col.child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(a.clone()),
                            )
                        }),
                )
                .child(status),
        )
        .into_any_element()
}

fn render_thought(state: &Entity<TextViewState>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .w_full()
        .min_w_0()
        .pl_2()
        .border_l_2()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(
            // Explicit style: parent muted color would otherwise disable
            // code-block highlighting (Kit "inverted surface" path).
            TextView::new(state).style(crate::theme::text_view_style(cx)),
        )
        .into_any_element()
}

/// Run of 2+ tool calls (thoughts between them included) that collapses into
/// one card: `(first tool, last tool)` when `ix` lies inside it. Leading and
/// trailing thoughts stay ordinary rows.
// ponytail: rescans the contiguous Tool/Thought block per row (O(run²) per
// frame); cache run bounds on the panel if transcripts ever get huge runs.
fn tool_run(entries: &[Entry], ix: usize) -> Option<(usize, usize)> {
    let grouped = |e: &Entry| matches!(e, Entry::Tool(_) | Entry::Thought(_));
    if !entries.get(ix).is_some_and(grouped) {
        return None;
    }
    let lo = entries[..ix]
        .iter()
        .rposition(|e| !grouped(e))
        .map_or(0, |p| p + 1);
    let hi = entries[ix..]
        .iter()
        .position(|e| !grouped(e))
        .map_or(entries.len(), |p| ix + p);
    let is_tool = |e: &Entry| matches!(e, Entry::Tool(_));
    let start = lo + entries[lo..hi].iter().position(is_tool)?;
    let end = lo + entries[lo..hi].iter().rposition(is_tool)?;
    let tools = entries[start..=end].iter().filter(|e| is_tool(e)).count();
    (tools >= 2 && (start..=end).contains(&ix)).then_some((start, end))
}

/// One card for a tool run: header (chevron, live title or `N steps`, status)
/// and, when open, the member rows indented below it. Opens by itself while a
/// tool waits for permission so Allow / Deny never hide.
fn render_tool_group(
    panel: &WeakEntity<AgentPanel>,
    entries: &[Entry],
    start: usize,
    end: usize,
    user_open: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let tools: Vec<&ToolEntry> = entries[start..=end]
        .iter()
        .filter_map(|e| match e {
            Entry::Tool(t) => Some(t),
            _ => None,
        })
        .collect();
    let open = user_open || tools.iter().any(|t| t.permission.is_some());
    let running = tools.iter().rev().find(|t| {
        matches!(
            t.status,
            ToolCallStatus::Pending | ToolCallStatus::InProgress
        )
    });
    let label: SharedString = match running {
        Some(t) => t.title.clone(),
        None => format!("{} steps", tools.len()).into(),
    };
    let status: AnyElement = if running.is_some() {
        Spinner::new().small().into_any_element()
    } else if tools.iter().any(|t| t.status == ToolCallStatus::Failed) {
        Icon::new(LucideIcon::CircleX)
            .small()
            .text_color(theme.danger)
            .into_any_element()
    } else {
        Icon::new(LucideIcon::Check)
            .small()
            .text_color(theme.success)
            .into_any_element()
    };
    let chevron = if open {
        LucideIcon::ChevronDown
    } else {
        LucideIcon::ChevronRight
    };
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .id(("agent-tool-group-toggle", start))
                .w_full()
                .gap_2()
                .items_center()
                .px_2()
                .py_0p5()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .cursor_pointer()
                .on_click({
                    let panel = panel.clone();
                    move |_, _, cx| {
                        let _ = panel.update(cx, |p, cx| p.toggle_tool_group(start, cx));
                    }
                })
                .child(
                    Icon::new(chevron)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(div().flex_1().min_w_0().text_sm().truncate().child(label))
                .child(status),
        )
        .when(open, |col| {
            col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .pl_3()
                    .children(entries[start..=end].iter().map(|e| match e {
                        Entry::Tool(t) => render_tool(panel, t, cx),
                        Entry::Thought(state) => render_thought(state, cx),
                        _ => div().into_any_element(),
                    })),
            )
        })
        .into_any_element()
}

fn render_tool(panel: &WeakEntity<AgentPanel>, tool: &ToolEntry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let status: AnyElement = match tool.status {
        ToolCallStatus::Completed => Icon::new(LucideIcon::Check)
            .small()
            .text_color(theme.success)
            .into_any_element(),
        ToolCallStatus::Failed => Icon::new(LucideIcon::CircleX)
            .small()
            .text_color(theme.danger)
            .into_any_element(),
        _ => Spinner::new().small().into_any_element(),
    };
    let tool_key = tool.id.to_string();
    v_flex()
        .w_full()
        .gap_1()
        .px_2()
        .py_0p5()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(tool_icon(tool.kind))
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(tool.title.clone()))
                        .when_some(tool.location.as_ref(), |col, path| {
                            col.child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(path.display().to_string()),
                            )
                        }),
                )
                .child(status),
        )
        .when_some(tool.permission.as_ref(), |col, pending| {
            // Full-width stack — short labels must not sit side-by-side.
            col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(pending.options.iter().map(|option| {
                        let panel = panel.clone();
                        let tool_id = tool.id.clone();
                        let option_id = option.option_id.clone();
                        let button = Button::new(SharedString::from(format!(
                            "agent-perm-{tool_key}-{}",
                            option.option_id
                        )))
                        .w_full()
                        .small()
                        .cursor_pointer()
                        .label(option.name.clone());
                        let button = match option.kind {
                            PermissionOptionKind::AllowOnce => button.primary(),
                            PermissionOptionKind::AllowAlways => button.outline(),
                            _ => button.danger().outline(),
                        };
                        button.on_click(move |_, _, cx| {
                            let _ = panel.update(cx, |panel, cx| {
                                panel.answer_permission(&tool_id, option_id.clone(), cx);
                            });
                        })
                    })),
            )
        })
        .into_any_element()
}

fn render_cursor_plan(
    panel: &WeakEntity<AgentPanel>,
    plan: &CursorPlanEntry,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let pending = plan.reply.is_some();
    let tool_call_id = plan.tool_call_id.clone();
    v_flex()
        .w_full()
        .gap_2()
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .p_3()
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(if pending { "Plan ready" } else { "Plan" }),
        )
        .when_some(plan.name.as_ref(), |col, name| {
            col.child(div().text_sm().child(name.clone()))
        })
        .when_some(plan.overview.as_ref(), |col, overview| {
            col.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(overview.clone()),
            )
        })
        .when(!plan.in_editor, |col| {
            col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .child(TextView::new(&plan.plan).style(crate::theme::text_view_style(cx))),
            )
        })
        .when(!plan.in_editor && !plan.todos.is_empty(), |col| {
            col.child(v_flex().w_full().gap_1().children(plan.todos.iter().map(
                |(content, status)| {
                    let (color, done) = match status {
                        CursorPlanTodoStatus::Completed => (theme.success, true),
                        CursorPlanTodoStatus::InProgress => (theme.warning, false),
                        CursorPlanTodoStatus::Cancelled => (theme.muted_foreground, true),
                        CursorPlanTodoStatus::Pending => (theme.muted_foreground, false),
                    };
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(status_mark(color))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_sm()
                                .when(done, |d| {
                                    d.text_color(theme.muted_foreground).line_through()
                                })
                                .child(content.clone()),
                        )
                },
            )))
        })
        .when(pending, |col| {
            let build_id = tool_call_id.clone();
            let reject_id = tool_call_id.clone();
            let build_panel = panel.clone();
            let reject_panel = panel.clone();
            col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Button::new(SharedString::from(format!(
                            "agent-plan-build-{tool_call_id}"
                        )))
                        .w_full()
                        .small()
                        .primary()
                        .cursor_pointer()
                        .label("Build it")
                        .on_click(move |_, _, cx| {
                            let id = build_id.clone();
                            let _ = build_panel.update(cx, |panel, cx| {
                                panel.build_create_plan(&id, cx);
                            });
                        }),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "agent-plan-reject-{tool_call_id}"
                        )))
                        .w_full()
                        .small()
                        .danger()
                        .outline()
                        .cursor_pointer()
                        .label("Reject")
                        .on_click(move |_, _, cx| {
                            let id = reject_id.clone();
                            let _ = reject_panel.update(cx, |panel, cx| {
                                panel.reject_create_plan(&id, cx);
                            });
                        }),
                    ),
            )
        })
        .into_any_element()
}

impl AgentPanel {
    /// Live status line: what the agent is doing right now (real tool title when possible).
    fn activity_label(&self) -> Option<SharedString> {
        if self.compacting {
            return Some("Compacting…".into());
        }
        match &self.status {
            Status::Installing => Some("Installing…".into()),
            Status::Starting => Some("Starting…".into()),
            Status::Opening => Some(
                match &self.opening {
                    Some(SessionOpen::Load(_)) => "Loading chat…",
                    Some(SessionOpen::Resume(_)) => "Resuming…",
                    _ => "Opening chat…",
                }
                .into(),
            ),
            Status::Ready if self.turn_running => {
                if let Some(label) = self.entries.iter().rev().find_map(|e| match e {
                    Entry::Subagent(sub)
                        if matches!(
                            sub.work,
                            SubagentWork::Running | SubagentWork::RequiresAction
                        ) =>
                    {
                        let name = sub.title.as_ref();
                        Some(match &sub.activity {
                            Some(a) => format!("{name} · {a}").into(),
                            None => format!("{name}…").into(),
                        })
                    }
                    _ => None,
                }) {
                    return Some(label);
                }
                if let Some(title) = self.entries.iter().rev().find_map(|e| match e {
                    Entry::Tool(tool)
                        if matches!(
                            tool.status,
                            ToolCallStatus::Pending | ToolCallStatus::InProgress
                        ) =>
                    {
                        Some(tool.title.clone())
                    }
                    _ => None,
                }) {
                    return Some(title);
                }
                match self.entries.last() {
                    Some(Entry::Thought(_)) => Some("Thinking…".into()),
                    Some(Entry::Agent(_)) => Some("Writing…".into()),
                    Some(Entry::Plan(_)) | Some(Entry::CursorPlan(_)) => Some("Planning…".into()),
                    Some(Entry::Subagent(sub)) => Some(format!("{}…", sub.title).into()),
                    _ => Some("Working…".into()),
                }
            }
            _ => None,
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let color = match &self.status {
            Status::Ready if self.turn_running => theme.warning,
            Status::Ready => theme.success,
            Status::Starting | Status::Installing | Status::Opening => theme.warning,
            Status::Failed(_) => theme.danger,
            _ => theme.muted_foreground,
        };
        let border = theme.border;
        let danger = theme.danger;
        let warning = theme.warning;
        let muted = theme.muted_foreground;
        let picking = matches!(self.status, Status::PickAgent);
        let can_new_chat =
            !self.turn_running && matches!(self.status, Status::Ready | Status::Failed(_));
        let builtin = builtin_agent(&self.settings);
        // Session title only — turn activity lives in the transcript footer.
        let title: SharedString = if picking {
            "Choose agent".into()
        } else {
            self.active
                .as_ref()
                .and_then(|id| self.chats.iter().find(|c| &c.id == id))
                .map(|c| c.title.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or("New chat")
                .into()
        };
        let switch = builtin
            .filter(|_| !picking)
            .map(|agent| self.render_agent_switch(agent, cx));
        h_flex()
            .w_full()
            .h(px(theme::PANEL_HEADER_ROW_H))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(border)
            .child(status_mark(color))
            .children(switch)
            .child(div().flex_1().min_w_0().truncate().text_sm().child(title))
            .when_some(self.usage, |row, u| {
                let pct = match (u.used, u.size > 0) {
                    (Some(used), true) => (used.saturating_mul(100)) / u.size,
                    _ => 0,
                };
                let color = if pct >= 95 {
                    danger
                } else if pct >= 80 {
                    warning
                } else {
                    muted
                };
                row.child(
                    div()
                        .id("agent-context-usage")
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(color)
                        .child(format_context_usage(u)),
                )
            })
            .child(
                Button::new("agent-new-chat")
                    .ghost()
                    .small()
                    .icon(LucideIcon::Plus)
                    .tooltip("New Chat")
                    .disabled(!can_new_chat)
                    .when(can_new_chat, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx))),
            )
            .when(self.info.as_ref().is_none_or(|i| i.can_load), |row| {
                row.child(self.render_history(cx))
            })
            .when(
                find_select(
                    &self.config_options,
                    Some(SessionConfigOptionCategory::Model),
                    "model",
                )
                .is_some(),
                |row| row.child(self.render_agent_settings(cx)),
            )
            .child(
                Button::new("agent-hide")
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .icon(LucideIcon::PanelRightClose)
                    .tooltip("Hide Agent Panel")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentPanelEvent::Hide))),
            )
            .into_any_element()
    }

    /// Header: current agent logo + chevron → Claude ↔ Cursor popover.
    fn render_agent_switch(&self, current: BuiltinAgent, cx: &mut Context<Self>) -> AnyElement {
        let locked = self.turn_running;
        let panel = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        Popover::new("agent-switch")
            .anchor(Anchor::TopLeft)
            .trigger(
                Button::new("agent-switch-button")
                    .ghost()
                    .small()
                    .tooltip(format!("Switch Agent · {}", current.display_name()))
                    .disabled(locked)
                    .when(!locked, |b| b.cursor_pointer())
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .child(material_icon(current.icon_stem(), 16.))
                            .child(
                                Icon::new(LucideIcon::ChevronsUpDown)
                                    .small()
                                    .text_color(muted),
                            ),
                    ),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let popover = cx.weak_entity();
                let theme = cx.theme();
                v_flex().w(px(220.)).children(
                    [BuiltinAgent::Claude, BuiltinAgent::Cursor]
                        .into_iter()
                        .map(|agent| {
                            let selected = agent == current;
                            let (panel, popover) = (panel.clone(), popover.clone());
                            ListItem::new(SharedString::from(format!(
                                "agent-switch-{}",
                                agent.slot_id()
                            )))
                            .selected(selected)
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                if let Some(p) = popover.upgrade() {
                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                }
                                _ = panel.update(cx, |this, cx| {
                                    this.request_switch_agent(agent, cx);
                                });
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .child(material_icon(agent.icon_stem(), 16.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .child(agent.display_name()),
                                    )
                                    .when(selected, |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Current"),
                                        )
                                    }),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    /// Accordion under the header (N Files pattern — not Kit Accordion).
    /// Collapsed = slim 5h/Week strip. Expanded = full details at content
    /// height (`flex_shrink_0`, no scroll) so the transcript keeps `flex_1`.
    fn render_plan_limits(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let has_bars = self
            .plan_limits
            .as_ref()
            .is_some_and(|l| l.session.is_some() || l.week.is_some());
        if !has_bars {
            // Nothing to show yet and Anthropic is refusing us: say so rather
            // than hiding the strip as if usage were unsupported.
            return self.plan_limits_rate_limited.then(|| {
                let theme = cx.theme();
                h_flex()
                    .id("agent-plan-usage-note")
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Plan usage unavailable — rate limited, retrying")
                    .into_any_element()
            });
        }
        let l = self.plan_limits.as_ref()?;
        let stale = self.plan_limits_stale;
        let theme = cx.theme();
        let open = self.plan_usage_open;
        let panel = cx.entity().downgrade();
        let limit_color = |pct: f32| {
            if pct >= 90.0 {
                theme.danger
            } else if pct >= 70.0 {
                theme.warning
            } else {
                theme.muted_foreground
            }
        };
        let compact_bar = |id: &'static str, label: &'static str, w: &limits::Window| {
            let pct = w.percent.clamp(0.0, 100.0);
            let color = limit_color(pct);
            h_flex()
                .id(id)
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(
                    Progress::new(SharedString::from(format!("{id}-bar")))
                        .flex_1()
                        .color(color)
                        .value(pct),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(color)
                        .child(format!("{pct:.0}%")),
                )
        };
        let chevron = if open {
            LucideIcon::ChevronDown
        } else {
            LucideIcon::ChevronRight
        };

        // Strip stays in-flow (always one row). Expanded detail is painted over
        // the transcript via `render_plan_limits_overlay` — not as a sibling
        // that steals `flex_1` from chat.
        Some(
            h_flex()
                .id("agent-plan-usage-toggle")
                .w_full()
                .flex_shrink_0()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .cursor_pointer()
                .when(stale, |row| row.opacity(0.55))
                .on_click({
                    let panel = panel.clone();
                    move |_, _, cx| {
                        _ = panel.update(cx, |this, cx| {
                            this.plan_usage_open = !this.plan_usage_open;
                            cx.notify();
                        });
                    }
                })
                .child(
                    Icon::new(chevron)
                        .small()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground),
                )
                .when_some(l.session.as_ref(), |row, w| {
                    row.child(compact_bar("agent-limit-session", "5h", w))
                })
                .when_some(l.week.as_ref(), |row, w| {
                    row.child(compact_bar("agent-limit-week", "Week", w))
                })
                .into_any_element(),
        )
    }

    /// Expanded plan usage — absolute over the transcript, not in the column flow.
    fn render_plan_limits_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.plan_usage_open {
            return None;
        }
        let l = self.plan_limits.as_ref()?;
        if l.session.is_none() && l.week.is_none() {
            return None;
        }
        let theme = cx.theme();
        let limit_color = |pct: f32| {
            if pct >= 90.0 {
                theme.danger
            } else if pct >= 70.0 {
                theme.warning
            } else {
                theme.muted_foreground
            }
        };
        let detail_bar = |id: SharedString, label: SharedString, w: &limits::Window| {
            let pct = w.percent.clamp(0.0, 100.0);
            let color = limit_color(pct);
            let resets = w
                .resets_at
                .as_ref()
                .map(|at| format!("Resets {}", limits::format_resets_local(at)));
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_sm().text_color(theme.foreground).child(label))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .text_color(color)
                                .child(format!("{pct:.0}%")),
                        ),
                )
                .when_some(resets, |col, text| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(text),
                    )
                })
                .child(
                    Progress::new(SharedString::from(format!("{id}-detail")))
                        .w_full()
                        .color(color)
                        .value(pct),
                )
        };
        let plan_subtitle: SharedString = match l.subscription.as_deref() {
            Some(plan) => format!("{plan} subscription usage").into(),
            None => "Claude subscription usage".into(),
        };

        let mut body = v_flex()
            .id("agent-plan-usage-detail")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .w_full()
            .gap_3()
            .px_3()
            .pt_2()
            .pb_2()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(plan_subtitle),
            )
            .when(self.plan_limits_stale, |body| {
                body.child(div().text_xs().text_color(theme.warning).child(
                    if self.plan_limits_rate_limited {
                        "Showing saved numbers — Anthropic is rate limiting usage checks; retrying."
                    } else {
                        "Showing saved numbers — couldn't refresh usage; retrying."
                    },
                ))
            });
        if let Some(w) = l.session.as_ref() {
            body = body.child(detail_bar(
                "agent-limit-session".into(),
                "5-hour limit".into(),
                w,
            ));
        }
        if let Some(w) = l.week.as_ref() {
            body = body.child(detail_bar(
                "agent-limit-week".into(),
                "Weekly · all models".into(),
                w,
            ));
        }
        if let Some(w) = l.week_opus.as_ref() {
            body = body.child(detail_bar(
                "agent-limit-opus".into(),
                "Weekly · Opus".into(),
                w,
            ));
        }
        if let Some(w) = l.week_sonnet.as_ref() {
            body = body.child(detail_bar(
                "agent-limit-sonnet".into(),
                "Weekly · Sonnet".into(),
                w,
            ));
        }
        Some(body.into_any_element())
    }

    /// Mode: prefer ACP `configOptions` (category mode), else legacy `modes`.
    fn render_mode_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let model_id = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        )
        .map(|m| m.current);
        if let Some(opt) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Mode),
            "mode",
        ) {
            let config_id = opt.config_id.clone();
            // Name/icon from the full agent list (current may be filtered out of picks).
            let current_name = opt
                .choices
                .iter()
                .find(|(id, _)| id == &opt.current)
                .map(|(_, n)| n.as_str())
                .unwrap_or("");
            let icon = mode_icon(&opt.current, current_name);
            let choices = filter_mode_choices(&opt.choices, model_id.as_deref());
            return self.render_bottom_select(
                "agent-mode",
                icon,
                &opt.name,
                current_name,
                &opt.current,
                &choices,
                self.config_controls_locked(),
                cx,
                move |this, id, cx| {
                    // Keep legacy mode state in sync for the header/tests.
                    if let Some(modes) = &mut this.modes {
                        modes.current_mode_id = id.clone().into();
                    }
                    this.set_config_value(config_id.clone(), id, cx);
                },
            );
        }
        let Some(modes) = self.modes.clone() else {
            return div().into_any_element();
        };
        let current = modes.current_mode_id.to_string();
        let raw: Vec<(String, String)> = modes
            .available_modes
            .iter()
            .map(|m| (m.id.to_string(), m.name.clone()))
            .collect();
        let current_name = raw
            .iter()
            .find(|(id, _)| id == &current)
            .map(|(_, n)| n.as_str())
            .unwrap_or(current.as_str());
        let icon = mode_icon(&current, current_name);
        let choices = filter_mode_choices(&raw, model_id.as_deref());
        self.render_bottom_select(
            "agent-mode",
            icon,
            "Mode",
            current_name,
            &current,
            &choices,
            self.config_controls_locked(),
            cx,
            |this, id, cx| this.set_mode(id, cx),
        )
    }

    /// Model family (Sonnet / Opus / …) when names parse with versions.
    fn render_model_family_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(split) = model_family_split(&self.config_options) else {
            return div().into_any_element();
        };
        let mut families = Vec::new();
        for c in &split.choices {
            if !families.iter().any(|f| f == &c.family) {
                families.push(c.family.clone());
            }
        }
        let choices: Vec<(String, String)> = families.into_iter().map(|f| (f.clone(), f)).collect();
        let config_id = split.config_id.clone();
        let all = split.choices.clone();
        let prefer_ctx = split.context_label.clone();
        self.render_bottom_select(
            "agent-model-family",
            LucideIcon::Cpu,
            "Model",
            &split.family,
            &split.family,
            &choices,
            self.config_controls_locked(),
            cx,
            move |this, family, cx| {
                let id = all
                    .iter()
                    .filter(|c| c.family == family)
                    .find(|c| display_context_label(&all, c).as_ref() == prefer_ctx.as_ref())
                    .or_else(|| all.iter().find(|c| c.family == family))
                    .map(|c| c.id.clone());
                let Some(id) = id else {
                    return;
                };
                this.set_config_value(config_id.clone(), id, cx);
            },
        )
    }

    /// Versions for the current family (`4.5`, `4.6`, …).
    fn render_model_version_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(split) = model_family_split(&self.config_options) else {
            return div().into_any_element();
        };
        let mut versions: Vec<(String, String)> = Vec::new();
        for c in &split.choices {
            if c.family != split.family {
                continue;
            }
            let Some(ver) = &c.version else {
                continue;
            };
            if versions.iter().any(|(_, v)| v == ver) {
                continue;
            }
            // Prefer the choice matching current context when several share a version.
            let id = split
                .choices
                .iter()
                .filter(|o| o.family == split.family && o.version.as_deref() == Some(ver.as_str()))
                .find(|o| display_context_label(&split.choices, o) == split.context_label)
                .or_else(|| {
                    split.choices.iter().find(|o| {
                        o.family == split.family && o.version.as_deref() == Some(ver.as_str())
                    })
                })
                .map(|o| o.id.clone())
                .unwrap_or_else(|| c.id.clone());
            versions.push((id, ver.clone()));
        }
        if versions.is_empty() {
            return div().into_any_element();
        }
        let current = split
            .choices
            .iter()
            .find(|c| c.family == split.family && c.version == split.version_label)
            .and_then(|c| {
                versions
                    .iter()
                    .find(|(_, v)| Some(v.as_str()) == c.version.as_deref())
                    .map(|(id, _)| id.clone())
            })
            .or_else(|| versions.first().map(|(id, _)| id.clone()))
            .unwrap_or_default();
        let config_id = split.config_id.clone();
        let version_label = versions
            .iter()
            .find(|(id, _)| id == &current)
            .map(|(_, n)| n.as_str())
            .unwrap_or(current.as_str());
        self.render_bottom_select(
            "agent-model-version",
            LucideIcon::Tag,
            "Version",
            version_label,
            &current,
            &versions,
            self.config_controls_locked(),
            cx,
            move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
        )
    }

    /// Context window (`200K` / `1M` / …) when the agent advertises variants.
    fn render_context_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(opt) = find_context_select(&self.config_options) {
            let config_id = opt.config_id.clone();
            let label = opt
                .choices
                .iter()
                .find(|(id, _)| id == &opt.current)
                .map(|(_, n)| n.as_str())
                .unwrap_or(opt.current.as_str());
            return self.render_bottom_select(
                "agent-context",
                LucideIcon::Maximize2,
                "Context",
                label,
                &opt.current,
                &opt.choices,
                self.config_controls_locked(),
                cx,
                move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
            );
        }
        let Some(split) = model_family_split(&self.config_options) else {
            return div().into_any_element();
        };
        let choices = context_choices(&split);
        if choices.len() < 2 {
            return div().into_any_element();
        }
        let current = split
            .context_label
            .as_ref()
            .and_then(|label| {
                choices
                    .iter()
                    .find(|(_, l)| l == label)
                    .map(|(id, _)| id.clone())
            })
            .or_else(|| choices.first().map(|(id, _)| id.clone()))
            .unwrap_or_default();
        let label = choices
            .iter()
            .find(|(id, _)| id == &current)
            .map(|(_, n)| n.as_str())
            .unwrap_or(current.as_str());
        let config_id = split.config_id.clone();
        self.render_bottom_select(
            "agent-model-context",
            LucideIcon::Maximize2,
            "Context",
            label,
            &current,
            &choices,
            self.config_controls_locked(),
            cx,
            move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
        )
    }

    /// Fast mode as a Kit Switch labeled "Fast" (On/Off select or boolean).
    fn render_fast_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(opt) = find_fast_option(&self.config_options) else {
            return div().into_any_element();
        };
        let checked = fast_is_on(opt);
        let busy = self.config_controls_locked();
        let panel = cx.entity().downgrade();
        // Match Mode/Model ghost-button icons (`theme.foreground`); gray when locked.
        let icon_color = if busy {
            // Same as a disabled ghost Button (`Button` disabled fg).
            cx.theme().muted_foreground.opacity(0.5)
        } else {
            cx.theme().foreground
        };
        h_flex()
            .id("agent-fast-mode-wrap")
            .gap_1()
            .items_center()
            .child(Icon::new(LucideIcon::Zap).small().text_color(icon_color))
            .child(
                Switch::new("agent-fast-mode")
                    .small()
                    .checked(checked)
                    .disabled(busy)
                    .tooltip(SharedString::from(opt.name.clone()))
                    .when(!busy, |s| s.cursor_pointer())
                    .on_click(move |on, _, cx| {
                        let on = *on;
                        _ = panel.update(cx, |this, cx| this.set_fast_mode(on, cx));
                    }),
            )
            .child(self.render_switch_label("Fast", icon_color, busy))
            .into_any_element()
    }

    /// Composer Switch label drawn here (not `Switch::label`) so a locked Switch
    /// grays its text like the Mode/Model ghost buttons.
    fn render_switch_label(&self, text: &'static str, color: Hsla, busy: bool) -> Div {
        div()
            .text_sm()
            .text_color(color)
            .when(busy, |d| d.cursor_not_allowed())
            .child(text)
    }

    /// OpusPlan as a Kit Switch — Claude only; sets the `opusplan` Model alias.
    fn render_opusplan_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.is_claude_agent() || find_opusplan_choice(&self.config_options).is_none() {
            return div().into_any_element();
        }
        let checked = opusplan_is_on(&self.prefs, &self.config_options);
        let busy = self.config_controls_locked();
        let panel = cx.entity().downgrade();
        // Match Mode/Model ghost-button icons (`theme.foreground`); gray when locked.
        let icon_color = if busy {
            // Same as a disabled ghost Button (`Button` disabled fg).
            cx.theme().muted_foreground.opacity(0.5)
        } else {
            cx.theme().foreground
        };
        let tooltip: SharedString = if !checked {
            "Opus in Plan mode, Sonnet otherwise (Claude)".into()
        } else if current_mode_is_plan(&self.modes, &self.config_options) {
            "On · Opus (Mode is Plan)".into()
        } else {
            // Sonnet here is correct — not a broken Switch.
            "On · Sonnet (Mode is not Plan) — pick Mode Plan for Opus".into()
        };
        h_flex()
            .id("agent-opusplan-wrap")
            .gap_1()
            .items_center()
            .child(
                Icon::new(LucideIcon::ListTodo)
                    .small()
                    .text_color(icon_color),
            )
            .child(
                Switch::new("agent-opusplan")
                    .small()
                    .checked(checked)
                    .disabled(busy)
                    .tooltip(tooltip)
                    .when(!busy, |s| s.cursor_pointer())
                    .on_click(move |on, _, cx| {
                        let on = *on;
                        _ = panel.update(cx, |this, cx| this.set_opusplan_mode(on, cx));
                    }),
            )
            .child(self.render_switch_label("Opus Plan", icon_color, busy))
            .into_any_element()
    }

    fn render_flat_model_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(opt) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        ) else {
            return div().into_any_element();
        };
        let choices = model_picker_choices(&opt.choices);
        if choices.is_empty() {
            return div().into_any_element();
        }
        let config_id = opt.config_id.clone();
        let current = if choices.iter().any(|(id, _)| id == &opt.current) {
            opt.current.clone()
        } else {
            choices[0].0.clone()
        };
        let label = choices
            .iter()
            .find(|(id, _)| id == &current)
            .map(|(_, n)| n.as_str())
            .unwrap_or(current.as_str());
        self.render_bottom_select(
            "agent-model",
            LucideIcon::Cpu,
            &opt.name,
            label,
            &current,
            &choices,
            self.config_controls_locked(),
            cx,
            move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
        )
    }

    /// Header Agent settings — stacked labeled rows (more knobs later).
    fn render_agent_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let locked = self.config_controls_locked();
        let panel = cx.entity().downgrade();
        let nested_open = self.nested_menu_open.clone();
        Popover::new("agent-settings")
            .anchor(Anchor::TopRight)
            // Built-in outside-click would eat picks in nested model menus
            // (detached layer); dismiss manually, skipping while one is open.
            .overlay_closable(false)
            .trigger(
                Button::new("agent-settings-button")
                    .ghost()
                    .small()
                    .icon(LucideIcon::SlidersHorizontal)
                    .tooltip("Agent settings")
                    .disabled(locked)
                    .when(!locked, |b| b.cursor_pointer()),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let Some(entity) = panel.upgrade() else {
                    return div().into_any_element();
                };
                let body = entity.update(cx, |this, cx| this.render_agent_settings_body(cx));
                let nested_open = nested_open.clone();
                let popover = cx.weak_entity();
                div()
                    .on_mouse_down_out(move |_, window, cx| {
                        if nested_open.get() {
                            return;
                        }
                        if let Some(p) = popover.upgrade() {
                            p.update(cx, |p, cx| p.dismiss(window, cx));
                        }
                    })
                    .child(body)
                    .into_any_element()
            })
            .into_any_element()
    }

    /// Settings body: one row per knob — `Label → controls…`.
    fn render_agent_settings_body(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w(px(420.))
            .gap_2()
            .p_2()
            .child(self.render_utility_model_setting_row(cx))
            .child(self.render_subagent_model_setting_row(cx))
            .into_any_element()
    }

    fn settings_model_families(split: &ModelFamilySplit) -> Vec<(String, String)> {
        let mut families = Vec::new();
        for c in &split.choices {
            if is_agent_default_model_label(&c.family) {
                continue;
            }
            if !families.iter().any(|(id, _)| id == &c.family) {
                families.push((c.family.clone(), c.family.clone()));
            }
        }
        families
    }

    /// `Subagent model → [Default|family] [version]` — Claude Code Agent/Explore.
    fn render_subagent_model_setting_row(&self, cx: &mut Context<Self>) -> AnyElement {
        // App-level pref — session reconnect must not freeze these controls.
        let locked = self.turn_running;
        let mute = cx.theme().muted_foreground;
        let sub_id = self.settings.subagent_model.as_deref();
        let split = model_family_split(&self.config_options);
        let sub_choice = sub_id
            .and_then(|id| {
                split
                    .as_ref()
                    .and_then(|s| s.choices.iter().find(|c| c.id == id))
            })
            .filter(|c| !is_agent_default_model_label(&c.family));

        let model_picker = if let Some(split) = split.as_ref() {
            let mut choices = Vec::with_capacity(split.choices.len() + 1);
            choices.push((String::new(), "Default".into()));
            choices.extend(Self::settings_model_families(split));
            let current = sub_choice.map(|c| c.family.clone()).unwrap_or_default();
            let label = if current.is_empty() {
                "Default"
            } else {
                current.as_str()
            };
            self.render_bottom_select(
                "agent-settings-subagent-model",
                LucideIcon::Bot,
                "Model",
                label,
                &current,
                &choices,
                locked,
                cx,
                |this, id, cx| {
                    if id.is_empty() {
                        this.set_subagent_model(None, cx);
                    } else {
                        this.set_subagent_model_family(id, cx);
                    }
                },
            )
        } else if let Some(opt) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        ) {
            let mut choices = Vec::with_capacity(opt.choices.len() + 1);
            choices.push((String::new(), "Default".into()));
            choices.extend(
                opt.choices
                    .into_iter()
                    .filter(|(_, name)| !is_agent_default_model_label(name)),
            );
            let current = match sub_id {
                None => String::new(),
                Some(id) => {
                    if choices.iter().any(|(cid, _)| cid == id) {
                        id.to_owned()
                    } else {
                        String::new()
                    }
                }
            };
            let label = if current.is_empty() {
                "Default"
            } else {
                choices
                    .iter()
                    .find(|(id, _)| id == &current)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(current.as_str())
            };
            self.render_bottom_select(
                "agent-settings-subagent-model",
                LucideIcon::Bot,
                "Model",
                label,
                &current,
                &choices,
                locked,
                cx,
                |this, id, cx| {
                    this.set_subagent_model(if id.is_empty() { None } else { Some(id) }, cx);
                },
            )
        } else {
            div()
                .text_xs()
                .text_color(mute)
                .child("Connect an agent to pick models")
                .into_any_element()
        };

        let version_picker = split.as_ref().and_then(|split| {
            let family = sub_choice?.family.as_str();
            let mut versions: Vec<(String, String)> = Vec::new();
            for c in &split.choices {
                if c.family != family {
                    continue;
                }
                let Some(ver) = &c.version else {
                    continue;
                };
                if versions.iter().any(|(_, v)| v == ver) {
                    continue;
                }
                versions.push((ver.clone(), ver.clone()));
            }
            if versions.is_empty() {
                return None;
            }
            let current = sub_choice
                .and_then(|c| c.version.clone())
                .unwrap_or_default();
            let label = if current.is_empty() {
                "—"
            } else {
                current.as_str()
            };
            Some(self.render_bottom_select(
                "agent-settings-subagent-version",
                LucideIcon::Tag,
                "Version",
                label,
                &current,
                &versions,
                locked,
                cx,
                |this, ver, cx| this.set_subagent_model_version(ver, cx),
            ))
        });

        h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("agent-settings-subagent-label")
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(mute)
                    .child("Subagent model"),
            )
            .child(model_picker)
            .children(version_picker)
            .into_any_element()
    }

    /// `Utility model → [Chat model|family] [version]` (Improve / titles / Git Suggest).
    fn render_utility_model_setting_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let locked = self.turn_running;
        let mute = cx.theme().muted_foreground;
        let silent_id = self.settings.silent_model.as_deref();
        let split = model_family_split(&self.config_options);
        let silent_choice = silent_id
            .and_then(|id| {
                split
                    .as_ref()
                    .and_then(|s| s.choices.iter().find(|c| c.id == id))
            })
            .filter(|c| !is_agent_default_model_label(&c.family));

        let model_picker = if let Some(split) = split.as_ref() {
            let mut choices = Vec::with_capacity(split.choices.len() + 1);
            choices.push((String::new(), "Chat model".into()));
            choices.extend(Self::settings_model_families(split));
            let current = silent_choice.map(|c| c.family.clone()).unwrap_or_default();
            let label = if current.is_empty() {
                "Chat model"
            } else {
                current.as_str()
            };
            self.render_bottom_select(
                "agent-settings-utility-model",
                LucideIcon::Cpu,
                "Model",
                label,
                &current,
                &choices,
                locked,
                cx,
                |this, id, cx| {
                    if id.is_empty() {
                        this.set_silent_model(None, cx);
                    } else {
                        this.set_silent_model_family(id, cx);
                    }
                },
            )
        } else if let Some(opt) = find_select(
            &self.config_options,
            Some(SessionConfigOptionCategory::Model),
            "model",
        ) {
            let mut choices = Vec::with_capacity(opt.choices.len() + 1);
            choices.push((String::new(), "Chat model".into()));
            choices.extend(
                opt.choices
                    .into_iter()
                    .filter(|(_, name)| !is_agent_default_model_label(name)),
            );
            let current = match silent_id {
                None => String::new(),
                Some(id) => {
                    if choices.iter().any(|(cid, _)| cid == id) {
                        id.to_owned()
                    } else {
                        String::new()
                    }
                }
            };
            let label = if current.is_empty() {
                "Chat model"
            } else {
                choices
                    .iter()
                    .find(|(id, _)| id == &current)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(current.as_str())
            };
            self.render_bottom_select(
                "agent-settings-utility-model",
                LucideIcon::Cpu,
                "Model",
                label,
                &current,
                &choices,
                locked,
                cx,
                |this, id, cx| {
                    this.set_silent_model(if id.is_empty() { None } else { Some(id) }, cx);
                },
            )
        } else {
            div()
                .text_xs()
                .text_color(mute)
                .child("Connect an agent to pick models")
                .into_any_element()
        };

        let version_picker = split.as_ref().and_then(|split| {
            let family = silent_choice?.family.as_str();
            let mut versions: Vec<(String, String)> = Vec::new();
            for c in &split.choices {
                if c.family != family {
                    continue;
                }
                let Some(ver) = &c.version else {
                    continue;
                };
                if versions.iter().any(|(_, v)| v == ver) {
                    continue;
                }
                versions.push((ver.clone(), ver.clone()));
            }
            if versions.is_empty() {
                return None;
            }
            let current = silent_choice
                .and_then(|c| c.version.clone())
                .unwrap_or_default();
            let label = if current.is_empty() {
                "—"
            } else {
                current.as_str()
            };
            Some(self.render_bottom_select(
                "agent-settings-utility-version",
                LucideIcon::Tag,
                "Version",
                label,
                &current,
                &versions,
                locked,
                cx,
                |this, ver, cx| this.set_silent_model_version(ver, cx),
            ))
        });

        // Claude-style context on the silent model id, else Cursor's separate
        // Context config (edits the open chat — silent jobs copy those prefs).
        let context_picker = if let (Some(split), Some(choice)) = (split.as_ref(), silent_choice) {
            let family = choice.family.as_str();
            let version = choice.version.as_deref();
            let mut contexts: Vec<(String, String)> = Vec::new();
            for c in &split.choices {
                if c.family != family || c.version.as_deref() != version {
                    continue;
                }
                let Some(label) = display_context_label(&split.choices, c) else {
                    continue;
                };
                if contexts.iter().any(|(_, l)| l == &label) {
                    continue;
                }
                contexts.push((label.clone(), label));
            }
            (contexts.len() >= 2).then(|| {
                let current = display_context_label(&split.choices, choice).unwrap_or_default();
                self.render_bottom_select(
                    "agent-settings-utility-context",
                    LucideIcon::Maximize2,
                    "Context",
                    if current.is_empty() {
                        "—"
                    } else {
                        current.as_str()
                    },
                    &current,
                    &contexts,
                    locked,
                    cx,
                    |this, ctx, cx| this.set_silent_model_context(ctx, cx),
                )
            })
        } else if let Some(opt) = find_context_select(&self.config_options) {
            let config_id = opt.config_id.clone();
            let label = opt
                .choices
                .iter()
                .find(|(id, _)| id == &opt.current)
                .map(|(_, n)| n.as_str())
                .unwrap_or(opt.current.as_str());
            Some(self.render_bottom_select(
                "agent-settings-utility-context",
                LucideIcon::Maximize2,
                "Context",
                label,
                &opt.current,
                &opt.choices,
                locked,
                cx,
                move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
            ))
        } else {
            None
        };

        let fast_toggle = find_fast_option(&self.config_options).map(|_| {
            // Same Fast Switch as the composer (open chat + silent inherit).
            self.render_fast_toggle(cx)
        });

        h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("agent-settings-utility-label")
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(mute)
                    .child("Utility model"),
            )
            .child(model_picker)
            .children(version_picker)
            .children(context_picker)
            .children(fast_toggle)
            .into_any_element()
    }

    /// Effort / other selects (not Mode, Model, Fast, or Context).
    fn render_extra_config_pickers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(options) = &self.config_options else {
            return Vec::new();
        };
        let busy = self.config_controls_locked();
        let context_id = find_context_select(&self.config_options).map(|s| s.config_id);
        options
            .iter()
            .filter(|o| {
                !matches!(
                    o.category,
                    Some(SessionConfigOptionCategory::Mode | SessionConfigOptionCategory::Model)
                ) && o.id.0.as_ref() != "mode"
                    && o.id.0.as_ref() != "model"
                    && !is_fast_option(o)
                    && context_id.as_deref() != Some(o.id.0.as_ref())
            })
            .filter_map(|o| {
                let opt = select_from_option(o)?;
                let icon = config_option_icon(o);
                let config_id = opt.config_id.clone();
                let popover_id: SharedString = format!("agent-config-{}", opt.config_id).into();
                let label = opt
                    .choices
                    .iter()
                    .find(|(id, _)| id == &opt.current)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or(opt.current.as_str());
                Some(self.render_bottom_select(
                    popover_id,
                    icon,
                    opt.name,
                    label,
                    &opt.current,
                    &opt.choices,
                    busy,
                    cx,
                    move |this, id, cx| this.set_config_value(config_id.clone(), id, cx),
                ))
            })
            .collect()
    }

    /// Composer-row Popover select (opens upward).
    #[allow(clippy::too_many_arguments)]
    fn render_bottom_select(
        &self,
        popover_id: impl Into<SharedString>,
        icon: LucideIcon,
        tooltip: impl Into<SharedString>,
        label: impl Into<SharedString>,
        current: &str,
        choices: &[(String, String)],
        busy: bool,
        cx: &mut Context<Self>,
        on_pick: impl Fn(&mut Self, String, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let popover_id: SharedString = popover_id.into();
        let tooltip: SharedString = tooltip.into();
        let label: SharedString = label.into();
        let panel = cx.entity().downgrade();
        let current = current.to_owned();
        let choices = choices.to_vec();
        let trigger_id: SharedString = format!("{popover_id}-button").into();
        let nested_open = self.nested_menu_open.clone();
        Popover::new(popover_id.clone())
            .anchor(Anchor::BottomLeft)
            .on_open_change(move |open, _, _| nested_open.set(*open))
            .trigger(
                Button::new(trigger_id)
                    .ghost()
                    .small()
                    .icon(icon)
                    .label(label)
                    .tooltip(tooltip)
                    .disabled(busy)
                    .when(!busy, |b| b.cursor_pointer()),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let popover = cx.weak_entity();
                let popover_id = popover_id.clone();
                // Fixed viewport when tall — `max_h` + `overflow_y_scrollbar`'s
                // `size_full` wrapper expands with content inside an auto-height
                // Popover, so the list never overflows and wheel scrolls the
                // composer row (`overflow_x_scroll`) instead. Match mention/slash
                // menus: definite height + `overflow_y_scroll`.
                let tall = choices.len() > 8;
                v_flex()
                    .id(SharedString::from(format!("{popover_id}-list")))
                    .w(px(200.))
                    .max_h(px(240.))
                    .when(tall, |col| col.h(px(240.)))
                    .overflow_y_scroll()
                    .children(choices.iter().enumerate().map(|(ix, (id, name))| {
                        let selected = id == &current;
                        let (panel, popover) = (panel.clone(), popover.clone());
                        let on_pick = on_pick.clone();
                        let id = id.clone();
                        // Index ids — empty / punctuated choice values break ElementId.
                        ListItem::new(SharedString::from(format!("{popover_id}-item-{ix}")))
                            .selected(selected)
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                if let Some(p) = popover.upgrade() {
                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                }
                                let id = id.clone();
                                let on_pick = on_pick.clone();
                                _ = panel.update(cx, |this, cx| on_pick(this, id, cx));
                            })
                            .child(div().text_sm().child(name.clone()))
                    }))
            })
            .into_any_element()
    }

    /// Past chats of this folder/workspace (newest first).
    fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let panel = cx.entity().downgrade();
        let chats = self.chats.clone();
        let active = self.active.clone();
        let busy = self.turn_running;
        Popover::new("agent-history")
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("agent-history-button")
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .icon(LucideIcon::MessagesSquare)
                    .tooltip("Chat History"),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let popover = cx.weak_entity();
                let theme = cx.theme();
                let now = now_secs();
                v_flex()
                    .w(px(300.))
                    .max_h(px(360.))
                    .overflow_y_scrollbar()
                    .when(chats.is_empty(), |col| {
                        col.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("No chats in this workspace yet."),
                        )
                    })
                    .children(chats.iter().map(|chat| {
                        let selected = active.as_deref() == Some(chat.id.as_str());
                        let usage = panel
                            .upgrade()
                            .and_then(|p| p.read(cx).usage_by_chat.get(&chat.id).copied());
                        let (open_panel, rename_panel, delete_panel) =
                            (panel.clone(), panel.clone(), panel.clone());
                        let (open_popover, rename_popover, delete_popover) =
                            (popover.clone(), popover.clone(), popover.clone());
                        let (open_id, rename_id, delete_id) =
                            (chat.id.clone(), chat.id.clone(), chat.id.clone());
                        ListItem::new(SharedString::from(format!("agent-chat-{}", chat.id)))
                            .selected(selected)
                            .disabled(busy)
                            .when(!busy, |row| row.cursor_pointer())
                            .on_click(move |_, window, cx| {
                                if let Some(p) = open_popover.upgrade() {
                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                }
                                let id = open_id.clone();
                                _ = open_panel
                                    .update(cx, |this, cx| this.switch_chat(id, window, cx));
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .truncate()
                                                    .child(chat.title.clone()),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(relative_time(chat.updated, now))
                                                    .when_some(usage, |row, u| {
                                                        row.child(format_context_usage(u))
                                                    }),
                                            ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "agent-chat-rename-{}",
                                            chat.id
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .icon(LucideIcon::Pencil)
                                        .tooltip("Rename Chat")
                                        .cursor_pointer()
                                        .on_click(
                                            move |_, window, cx| {
                                                cx.stop_propagation();
                                                if let Some(p) = rename_popover.upgrade() {
                                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                                }
                                                let id = rename_id.clone();
                                                _ = rename_panel.update(cx, |this, cx| {
                                                    this.confirm_rename_chat(id, window, cx);
                                                });
                                            },
                                        ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "agent-chat-delete-{}",
                                            chat.id
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .icon(LucideIcon::Trash)
                                        .tooltip("Delete Chat")
                                        .disabled(busy && selected)
                                        .when(!(busy && selected), |b| b.cursor_pointer())
                                        .on_click(
                                            move |_, window, cx| {
                                                cx.stop_propagation();
                                                if let Some(p) = delete_popover.upgrade() {
                                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                                }
                                                let id = delete_id.clone();
                                                _ = delete_panel.update(cx, |this, cx| {
                                                    this.confirm_delete_chat(id, window, cx);
                                                });
                                            },
                                        ),
                                    ),
                            )
                    }))
            })
            .into_any_element()
    }

    fn render_pick_agent_button(
        &self,
        agent: BuiltinAgent,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("agent-pick-{}", agent.slot_id()));
        let button = Button::new(id)
            .cursor_pointer()
            .label(agent.display_name())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(material_icon(agent.icon_stem(), 16.)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.request_switch_agent(agent, cx);
            }));
        if primary {
            button.primary().into_any_element()
        } else {
            button.outline().into_any_element()
        }
    }

    /// Centered message for every state without a live session.
    fn render_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let name = self.agent_name.clone();
        let col = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .text_center();
        let title = |text: SharedString| div().text_sm().child(text);
        let hint = |text: SharedString| div().text_xs().text_color(muted).child(text);
        if matches!(self.status, Status::PickAgent) {
            let claude = self.render_pick_agent_button(BuiltinAgent::Claude, true, cx);
            let cursor = self.render_pick_agent_button(BuiltinAgent::Cursor, false, cx);
            return col
                .child(title("Which agent?".into()))
                .child(hint(
                    "Claude uses your Claude Code login. Cursor uses your Cursor login. \
                     Chats stay separate."
                        .into(),
                ))
                .child(
                    v_flex()
                        .gap_2()
                        .w_full()
                        .max_w(px(280.))
                        .children([claude, cursor]),
                )
                .into_any_element();
        }
        match &self.status {
            Status::Idle if self.roots.is_empty() => col
                .child(hint("Open a folder to use the agent.".into()))
                .into_any_element(),
            Status::PickAgent => unreachable!("handled above"),
            Status::Opening if matches!(self.opening, Some(SessionOpen::Load(_))) => col
                .child(Spinner::new())
                .child(hint("Loading chat…".into()))
                .into_any_element(),
            Status::Idle
            | Status::Starting
            | Status::Opening
            | Status::Suspended
            | Status::Ready => col
                .child(Spinner::new())
                .child(hint(format!("Starting {name}…").into()))
                .into_any_element(),
            Status::NotInstalled | Status::Installing => {
                let installing = matches!(self.status, Status::Installing);
                let cursor = self
                    .settings
                    .command
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|c| c == CURSOR_COMMAND);
                let hint_text = if cursor {
                    "Install downloads the Cursor Agent CLI into Isengard's data folder \
                     (not your PATH / Cursor.app). It signs in with your Cursor login."
                } else {
                    "Install downloads the Claude Agent adapter into Isengard's data \
                     folder (runs on Bun). It signs in with your Claude Code login."
                };
                col.child(title(format!("{name} is not installed").into()))
                    .child(hint(hint_text.into()))
                    .child(
                        Button::new("agent-install")
                            .primary()
                            .cursor_pointer()
                            .icon(LucideIcon::Download)
                            .label("Install")
                            .loading(installing)
                            .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
                    )
                    .when_some(self.install_error.clone(), |col, err| {
                        col.child(div().text_xs().text_color(theme.danger).child(err))
                    })
                    .into_any_element()
            }
            Status::LoginRequired(methods) => col
                .child(title(format!("Sign in to {name}").into()))
                .child(hint(if methods.is_empty() {
                    "Sign in with the agent's own CLI, then press Retry.".into()
                } else {
                    "Login runs in the terminal. When it finishes we reconnect and authenticate."
                        .into()
                }))
                .child(h_flex().flex_wrap().justify_center().gap_2().children(
                    methods.iter().enumerate().map(|(i, method)| {
                        let method = method.clone();
                        let button = Button::new(SharedString::from(format!("agent-login-{i}")))
                            .cursor_pointer()
                            .icon(LucideIcon::LogIn)
                            .label(method.name.clone())
                            .when_some(method.description.clone(), |b, d| b.tooltip(d));
                        if i == 0 {
                            button.primary()
                        } else {
                            button.outline()
                        }
                        .on_click(cx.listener(move |this, _, _, cx| this.login(&method, cx)))
                    }),
                ))
                .child(
                    Button::new("agent-retry")
                        .outline()
                        .cursor_pointer()
                        .icon(LucideIcon::RotateCw)
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                )
                .into_any_element(),
            Status::Failed(message) => col
                .child(title(format!("{name} stopped").into()))
                .child(
                    div()
                        .max_w_full()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(message.clone()),
                )
                .child(
                    Button::new("agent-retry")
                        .primary()
                        .cursor_pointer()
                        .icon(LucideIcon::RotateCw)
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                )
                .into_any_element(),
        }
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let busy = self.turn_running;
        let activity = self.activity_label();
        let body = if self.entries.is_empty() {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p_4()
                .text_center()
                .text_xs()
                .text_color(muted)
                .child(format!("Ask {} about this workspace.", self.agent_name))
                .into_any_element()
        } else {
            let panel = cx.entity().downgrade();
            MessageScroller::new(
                "agent-transcript",
                self.scroller.clone(),
                move |ix, _, cx| {
                    let Some(this) = panel.upgrade() else {
                        return div().into_any_element();
                    };
                    let this = this.read(cx);
                    match (this.entries.get(ix), tool_run(&this.entries, ix)) {
                        // Drawn inside the run's first row.
                        (Some(_), Some((start, _))) if start != ix => div().into_any_element(),
                        (Some(Entry::Tool(first)), Some((_, end))) => {
                            let open = this.tool_groups_open.contains(&first.id.to_string());
                            div()
                                .id(("agent-entry", ix))
                                .w_full()
                                .px_3()
                                .py_0p5()
                                .child(render_tool_group(&panel, &this.entries, ix, end, open, cx))
                                .into_any_element()
                        }
                        (Some(entry), _) => render_entry(&panel, entry, ix, cx),
                        (None, _) => div().into_any_element(),
                    }
                },
            )
            // ~half the pane below the latest row so long chats can sit mid-
            // viewport (Cursor-style), not glued to the composer.
            .with_bottom_space(relative(0.5))
            .size_full()
            .into_any_element()
        };
        // In-chat activity (not only the header spinner) so a long transcript
        // still shows that a turn is running at the bottom of the pane.
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().w_full().child(body))
            .when(busy, |col| {
                col.child(
                    h_flex()
                        .id("agent-chat-busy")
                        .w_full()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .child(Spinner::new().small())
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(activity.unwrap_or_else(|| "Working…".into())),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_composer(&self, ready: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        // Open-chat turn only — Suggest / title silent jobs must not look like
        // the chat is busy. Improve swaps its own icon to cancel (not Stop).
        let chat_busy = self.turn_running;
        let improving = matches!(self.silent, Some(SilentTurn::Improve { .. }));
        let queueing = chat_busy;
        let draft_plain = {
            let content = self.input.read(cx).content();
            text_without_tokens(content.text(), content.tokens())
        };
        let draft = {
            let input = self.input.read(cx);
            !draft_plain.is_empty() || !input.tokens().is_empty() || !self.attachments.is_empty()
        };
        // Send stays available while a user turn runs — it queues. Stop is
        // separate. Suggest/title do not switch Send→Queue.
        let can_send = ready && draft && !improving;
        // Improve runs on a throwaway session, so a user turn does not block it.
        let can_improve = ready && self.silent.is_none() && !draft_plain.is_empty();
        // Stop is for the open chat turn only — Improve cancel is the × on
        // the Improve control (must not call `stop`, which cancels home too).
        let stop = chat_busy.then(|| {
            // Lucide `Square` is stroke-only (hollow); stop needs a solid block.
            Button::new("agent-stop")
                .danger()
                .small()
                .cursor_pointer()
                .child(
                    div()
                        .size_2()
                        .flex_shrink_0()
                        .bg(theme.button_danger_foreground),
                )
                .label("Stop")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                .into_any_element()
        });
        let improve = if improving {
            Button::new("agent-improve")
                .ghost()
                .small()
                .icon(LucideIcon::CircleX)
                .tooltip("Cancel improve")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.abort_silent(cx)))
                .into_any_element()
        } else {
            Button::new("agent-improve")
                .ghost()
                .small()
                .icon(LucideIcon::PencilSparkles)
                .tooltip("Improve prompt")
                .disabled(!can_improve)
                .when(can_improve, |b| {
                    b.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.request_improve_prompt(cx);
                    }))
                })
                .into_any_element()
        };
        let send = Button::new("agent-send")
            .primary()
            .small()
            .icon(LucideIcon::ArrowUp)
            .label(if queueing { "Queue" } else { "Send" })
            .disabled(!can_send)
            .when(can_send, |b| {
                b.cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            })
            .into_any_element();
        let actions = h_flex()
            .gap_1()
            .items_center()
            .child(improve)
            .children(stop)
            .child(send);
        let hint = if queueing {
            if self.outbound.is_empty() {
                "@ · / · Enter to queue".to_owned()
            } else {
                format!("{} queued · Enter to queue", self.outbound.len())
            }
        } else {
            "@ files · / commands · Enter to send".to_owned()
        };
        let panel = cx.entity().downgrade();
        let muted = theme.muted_foreground;
        let border = theme.border;
        let chips = (!self.attachments.is_empty()).then(|| self.render_attachment_chips(cx));
        let mention = self
            .mention
            .as_ref()
            .map(|m| self.render_mention_menu(m, cx));
        let slash = self.slash.as_ref().map(|m| self.render_slash_menu(m, cx));
        let roots = self.roots.clone();
        // Drop target for tree / editor-tab / OS file drags → attach chips.
        // Outer composer + prompt wrapper: GPUI hits the deepest matching
        // listener, so the Textarea area still attaches.
        v_flex()
            .id("agent-composer")
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(border)
            .drag_over::<TreeEntryDrag>(|this, _, _, cx| this.bg(cx.theme().drop_target))
            .on_drop(cx.listener(|_, d: &TreeEntryDrag, _, cx| {
                cx.emit(AgentPanelEvent::AttachPath(d.path.clone()));
            }))
            .drag_over::<EditorTabDrag>(|this, _, _, cx| this.bg(cx.theme().drop_target))
            .on_drop(cx.listener(|_, d: &EditorTabDrag, _, cx| {
                cx.emit(AgentPanelEvent::AttachPath(d.path.clone()));
            }))
            .drag_over::<ExternalPaths>(|this, _, _, cx| this.bg(cx.theme().drop_target))
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                for path in paths.paths() {
                    cx.emit(AgentPanelEvent::AttachPath(path.clone()));
                }
            }))
            .children(chips)
            .children(mention)
            .children(slash)
            .child(
                div()
                    .id("agent-prompt-drop")
                    .w_full()
                    .drag_over::<TreeEntryDrag>(|this, _, _, cx| this.bg(cx.theme().drop_target))
                    .on_drop(cx.listener(|_, d: &TreeEntryDrag, _, cx| {
                        cx.emit(AgentPanelEvent::AttachPath(d.path.clone()));
                    }))
                    .drag_over::<EditorTabDrag>(|this, _, _, cx| this.bg(cx.theme().drop_target))
                    .on_drop(cx.listener(|_, d: &EditorTabDrag, _, cx| {
                        cx.emit(AgentPanelEvent::AttachPath(d.path.clone()));
                    }))
                    .drag_over::<ExternalPaths>(|this, _, _, cx| this.bg(cx.theme().drop_target))
                    .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                        for path in paths.paths() {
                            cx.emit(AgentPanelEvent::AttachPath(path.clone()));
                        }
                    }))
                    .child(
                        // `@` mentions are Kit inline tokens inside the prompt Textarea.
                        Textarea::new(&self.input)
                            .disabled(improving)
                            .token(move |ctx, _, cx| render_mention_token(ctx, &roots, cx))
                            .on_paste(move |item, _window, cx| {
                                panel
                                    .update(cx, |panel, cx| panel.handle_composer_paste(item, cx))
                                    .unwrap_or(false)
                            }),
                    ),
            )
            // Config band then attach/hint/Send. Always reserve one control-row
            // height so first options / session open do not shove the textarea.
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        v_flex()
                            .id("agent-composer-config-band")
                            .w_full()
                            .min_h(px(theme::AGENT_COMPOSER_CONFIG_ROW_H))
                            .justify_center()
                            .when(self.has_composer_config_controls(), |band| {
                                band.child(self.render_composer_config_row(cx))
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        Button::new("agent-attach-file")
                                            .ghost()
                                            .small()
                                            .icon(LucideIcon::Paperclip)
                                            .tooltip("Attach files… (or drop from tree / tab / OS)")
                                            .disabled(chat_busy || improving)
                                            .when(!(chat_busy || improving), |b| b.cursor_pointer())
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(AgentPanelEvent::AttachFromDisk)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(hint),
                                    ),
                            )
                            .child(actions),
                    ),
            )
            .when(!self.outbound.is_empty(), |col| {
                col.child(self.render_outbound_queue(cx))
            })
            .into_any_element()
    }

    /// Waiting prompts under the composer — remove with ghost `CircleX`.
    fn render_outbound_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let n = self.outbound.len();
        v_flex()
            .id("agent-outbound-queue")
            .w_full()
            .gap_1()
            .p_2()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if n == 1 {
                        "Queued — sends when this turn ends".to_owned()
                    } else {
                        format!("Queued ({n}) — send in order when this turn ends")
                    }),
            )
            .children(self.outbound.iter().enumerate().map(|(ix, item)| {
                let preview = queued_preview(item);
                h_flex()
                    .id(SharedString::from(format!("agent-outbound-{ix}")))
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(preview))
                    .child(
                        Button::new(SharedString::from(format!("agent-outbound-remove-{ix}")))
                            .ghost()
                            .small()
                            .icon(LucideIcon::CircleX)
                            .tooltip("Remove from queue")
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_outbound(ix, cx);
                            })),
                    )
            }))
            .into_any_element()
    }

    fn has_composer_config_controls(&self) -> bool {
        self.modes.is_some()
            || self
                .config_options
                .as_ref()
                .is_some_and(|opts| !opts.is_empty())
    }

    /// Mode / Model / Version / Context / Fast / Effort on the left (scroll);
    /// OpusPlan pinned right via `justify_between` on Claude when advertised.
    /// Claude OpusPlan on hides Model/Version/Context; Cursor / other agents
    /// keep the Model row (Utility already lists every advertised model).
    fn render_composer_config_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let show_model_pickers = self.composer_shows_model_pickers();
        let left = h_flex()
            .id("agent-composer-config-left")
            .min_w_0()
            .flex_1()
            .gap_1()
            .items_center()
            .overflow_x_scroll()
            .when(
                find_select(
                    &self.config_options,
                    Some(SessionConfigOptionCategory::Mode),
                    "mode",
                )
                .is_some()
                    || self.modes.is_some(),
                |row| row.child(self.render_mode_picker(cx)),
            )
            .when(
                show_model_pickers && model_family_split(&self.config_options).is_some(),
                |row| {
                    row.child(self.render_model_family_picker(cx))
                        .child(self.render_model_version_picker(cx))
                },
            )
            .when(
                show_model_pickers
                    && model_family_split(&self.config_options).is_none()
                    && find_select(
                        &self.config_options,
                        Some(SessionConfigOptionCategory::Model),
                        "model",
                    )
                    .is_some(),
                |row| row.child(self.render_flat_model_picker(cx)),
            )
            .when(
                show_model_pickers
                    && (find_context_select(&self.config_options).is_some()
                        || model_family_split(&self.config_options)
                            .is_some_and(|s| context_choices(&s).len() >= 2)),
                |row| row.child(self.render_context_picker(cx)),
            )
            .when(find_fast_option(&self.config_options).is_some(), |row| {
                row.child(self.render_fast_toggle(cx))
            })
            .children(self.render_extra_config_pickers(cx));
        h_flex()
            .id("agent-composer-config")
            .w_full()
            .min_w_0()
            .h(px(theme::AGENT_COMPOSER_CONFIG_ROW_H))
            .gap_1()
            .items_center()
            .justify_between()
            .child(left)
            .when(
                self.is_claude_agent() && find_opusplan_choice(&self.config_options).is_some(),
                |row| {
                    row.child(
                        h_flex()
                            .id("agent-composer-config-right")
                            .flex_none()
                            .items_center()
                            .child(self.render_opusplan_toggle(cx)),
                    )
                },
            )
            .into_any_element()
    }

    fn render_mention_menu(&self, menu: &MentionMenu, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = menu.selected;
        // Items are direct children of the scroll container so
        // `ScrollHandle::scroll_to_item` indexes match ↑↓ selection.
        v_flex()
            .id("agent-mention-menu")
            .w_full()
            .max_h(px(200.))
            .gap_0()
            .py_0p5()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .when(menu.hits.is_empty(), |col| {
                col.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("No matches"),
                )
            })
            .children(menu.hits.iter().enumerate().map(|(ix, hit)| {
                let label = if hit.is_dir {
                    format!("{}/", hit.label.trim_end_matches('/'))
                } else {
                    hit.label.clone()
                };
                let is_dir = hit.is_dir;
                let is_root = self.roots.iter().any(|r| r == &hit.path);
                let icon = material_path_icon(&hit.path, is_dir, is_root, cx);
                ListItem::new(SharedString::from(format!("agent-mention-{ix}")))
                    .w_full()
                    .selected(ix == selected)
                    .cursor_pointer()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .child(icon)
                            .child(div().min_w_0().flex_1().truncate().text_xs().child(label)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_mention(ix, window, cx);
                    }))
            }))
            .into_any_element()
    }

    fn render_slash_menu(&self, menu: &SlashMenu, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = menu.selected;
        v_flex()
            .id("agent-slash-menu")
            .w_full()
            .max_h(px(200.))
            .gap_0()
            .py_0p5()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .when(menu.hits.is_empty(), |col| {
                col.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("No matching commands"),
                )
            })
            .children(menu.hits.iter().enumerate().map(|(ix, cmd)| {
                let name = format!("/{}", cmd.name.trim_start_matches('/'));
                let description = cmd.description.clone();
                ListItem::new(SharedString::from(format!("agent-slash-{ix}")))
                    .w_full()
                    .selected(ix == selected)
                    .cursor_pointer()
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_0()
                            .px_1p5()
                            .py_0p5()
                            .child(div().text_xs().truncate().child(name))
                            .when(!description.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(theme.muted_foreground)
                                        .child(description),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_slash(ix, window, cx);
                    }))
            }))
            .into_any_element()
    }

    fn render_attachment_chips(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        // Bottom-align so short file/folder chips sit on the same baseline as
        // taller image thumbs (not floating at the top of the row).
        h_flex()
            .w_full()
            .gap_2()
            .flex_wrap()
            .items_end()
            .children(self.attachments.iter().enumerate().map(|(ix, attachment)| {
                let remove = Button::new(SharedString::from(format!("agent-attach-x-{ix}")))
                    .ghost()
                    .xsmall()
                    .icon(LucideIcon::CircleX)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_attachment(ix, cx);
                    }));
                let body: AnyElement = if let Some(Some(thumb)) = self.attachment_thumbs.get(ix) {
                    render_image_thumb(
                        thumb,
                        SharedString::from(format!("agent-attach-img-{ix}")),
                        theme.border,
                        px(40.),
                        None,
                    )
                } else {
                    let label = attachment.label();
                    let icon = match attachment {
                        Attachment::Snippet { .. } => Icon::new(LucideIcon::SquareTerminal)
                            .text_color(theme.muted_foreground)
                            .into_any_element(),
                        Attachment::File { path, .. } => {
                            let is_root = self.roots.iter().any(|r| r == path);
                            material_path_icon(path, path.is_dir(), is_root, cx)
                        }
                        Attachment::Image { path: Some(p), .. } => {
                            material_path_icon(p, false, false, cx)
                        }
                        Attachment::Image { label, .. } => {
                            material_path_icon(Path::new(label.as_str()), false, false, cx)
                        }
                    };
                    h_flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .bg(theme.muted.opacity(0.35))
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .child(icon)
                        .child(div().min_w_0().truncate().child(label))
                        .into_any_element()
                };
                // Kit Attachment pattern: × rides the upper trailing corner.
                div()
                    .id(SharedString::from(format!("agent-attach-{ix}")))
                    .relative()
                    .flex_none()
                    .pt(px(6.))
                    .pr(px(6.))
                    .child(body)
                    .child(div().absolute().top_0().right_0().child(remove))
                    .into_any_element()
            }))
            .into_any_element()
    }
}

impl Render for AgentPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_pending_improve(window, cx);
        let ready = matches!(self.status, Status::Ready);
        // Keep the transcript on screen while reconnecting / replaying into it.
        let show_transcript = ready
            || (!self.entries.is_empty()
                && matches!(
                    self.status,
                    Status::Starting | Status::Opening | Status::Suspended
                ));
        // Mount the composer with the transcript so Ready doesn't shove history
        // up when Send appears (Send stays disabled until the session is ready).
        let show_composer = show_transcript
            || matches!(
                self.status,
                Status::Ready | Status::Starting | Status::Opening | Status::Suspended
            );
        v_flex()
            .id("agent-panel")
            // So `⌘N` / `Ctrl+N` maps to NewAgentChat while this panel (composer) is focused.
            .key_context("Agent")
            .size_full()
            .min_w_0()
            .bg(cx.theme().sidebar)
            .on_action(
                cx.listener(|this, _: &crate::app::NewAgentChat, window, cx| {
                    this.new_chat(window, cx);
                }),
            )
            .child(self.render_header(cx))
            .children(self.render_plan_limits(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .child(if show_transcript {
                        self.render_transcript(cx)
                    } else {
                        self.render_state(cx)
                    })
                    // After transcript so the expand paints on top of chat.
                    .children(self.render_plan_limits_overlay(cx)),
            )
            // **N Files** sits on top of the composer (the chat input), not under usage.
            .children(self.render_sticky_file_changes(cx))
            .when(show_composer, |col| {
                col.child(self.render_composer(ready, cx))
            })
    }
}

#[cfg(test)]
mod default_model_label_tests {
    use super::is_agent_default_model_label;

    #[test]
    fn collapses_acp_default_variants() {
        assert!(is_agent_default_model_label("Default"));
        assert!(is_agent_default_model_label("Default (recommended)"));
        assert!(is_agent_default_model_label("default(recommended)"));
        assert!(!is_agent_default_model_label("Opus"));
        assert!(!is_agent_default_model_label("Sonnet"));
        assert!(!is_agent_default_model_label("Fable"));
    }
}

#[cfg(test)]
mod silent_model_override_tests {
    use super::{ConfigSelect, apply_silent_model_override};
    use crate::acp::SilentConfigValue;

    fn model_select(current: &str) -> ConfigSelect {
        ConfigSelect {
            config_id: "model".into(),
            name: "Model".into(),
            current: current.into(),
            choices: vec![
                ("sonnet-4-5".into(), "Sonnet 4.5".into()),
                ("haiku-4-5".into(), "Haiku 4.5".into()),
            ],
        }
    }

    fn model_value(configs: &[(String, SilentConfigValue)]) -> Option<&str> {
        configs.iter().find_map(|(id, v)| {
            if id != "model" {
                return None;
            }
            match v {
                SilentConfigValue::Select(s) => Some(s.as_str()),
                _ => None,
            }
        })
    }

    #[test]
    fn overrides_when_silent_model_is_offered() {
        let mut configs = vec![
            ("mode".into(), SilentConfigValue::Select("code".into())),
            (
                "model".into(),
                SilentConfigValue::Select("sonnet-4-5".into()),
            ),
        ];
        apply_silent_model_override(
            &mut configs,
            Some(&model_select("sonnet-4-5")),
            Some("haiku-4-5"),
        );
        assert_eq!(model_value(&configs), Some("haiku-4-5"));
        assert!(matches!(
            configs[0].1,
            SilentConfigValue::Select(ref s) if s == "code"
        ));
    }

    #[test]
    fn leaves_chat_model_when_unset_or_invalid() {
        let mut configs = vec![(
            "model".into(),
            SilentConfigValue::Select("sonnet-4-5".into()),
        )];
        apply_silent_model_override(&mut configs, Some(&model_select("sonnet-4-5")), None);
        assert_eq!(model_value(&configs), Some("sonnet-4-5"));

        apply_silent_model_override(
            &mut configs,
            Some(&model_select("sonnet-4-5")),
            Some("missing-id"),
        );
        assert_eq!(model_value(&configs), Some("sonnet-4-5"));
    }

    #[test]
    fn pick_silent_model_id_prefers_family_then_version() {
        use super::{ModelChoice, pick_silent_model_id};
        let choices = vec![
            ModelChoice {
                family: "Sonnet".into(),
                id: "sonnet-4-5".into(),
                version: Some("4.5".into()),
                context: None,
            },
            ModelChoice {
                family: "Sonnet".into(),
                id: "sonnet-4-6".into(),
                version: Some("4.6".into()),
                context: None,
            },
            ModelChoice {
                family: "Haiku".into(),
                id: "haiku-4-5".into(),
                version: Some("4.5".into()),
                context: None,
            },
        ];
        assert_eq!(
            pick_silent_model_id(&choices, "Haiku", None, None).as_deref(),
            Some("haiku-4-5")
        );
        assert_eq!(
            pick_silent_model_id(&choices, "Sonnet", Some("4.6"), None).as_deref(),
            Some("sonnet-4-6")
        );
    }
}

#[cfg(test)]
mod mode_filter_tests {
    // Avoid `use super::*` — it pulls gpui_kit's `#[test]` macro into scope.
    use super::filter_mode_choices;

    #[test]
    fn hides_auto_below_claude_4_6() {
        let choices = vec![
            ("ask".into(), "Ask".into()),
            ("auto".into(), "Auto".into()),
            ("plan".into(), "Plan".into()),
        ];
        let ids = |model: &str| {
            filter_mode_choices(&choices, Some(model))
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("sonnet-4-5"), vec!["ask", "plan"]);
        assert_eq!(ids("claude-haiku-4-5-20251001"), vec!["ask", "plan"]);
        assert_eq!(ids("sonnet-4-6"), vec!["ask", "auto", "plan"]);
        assert_eq!(ids("opus-5"), vec!["ask", "auto", "plan"]);
        // Non-Claude agents keep Auto.
        assert_eq!(ids("gpt-4o"), vec!["ask", "auto", "plan"]);
    }
}

#[cfg(test)]
mod opusplan_tests {
    use super::{
        current_mode_is_plan, is_opusplan_model_choice, is_opusplan_model_id, model_picker_choices,
        pick_opusplan_id, prefs_want_opusplan,
    };
    use crate::config::{AgentPrefValue, AgentPrefs};

    #[test]
    fn detects_opusplan_ids_and_names() {
        assert!(is_opusplan_model_id("opusplan"));
        assert!(is_opusplan_model_id("opusplan[1m]"));
        assert!(is_opusplan_model_id("OpusPlan"));
        assert!(!is_opusplan_model_id("opus-5"));
        assert!(!is_opusplan_model_id("opusplan-extra"));
        assert!(is_opusplan_model_choice("x", "Opus Plan Mode"));
        assert!(is_opusplan_model_choice("x", "Opus Plan"));
        assert!(!is_opusplan_model_choice("opus-5", "Opus 5"));
    }

    #[test]
    fn pick_prefers_1m_when_requested() {
        let choices = vec![
            ("opusplan".into(), "Opus Plan Mode".into()),
            ("opusplan[1m]".into(), "Opus Plan Mode 1M".into()),
            ("sonnet-4-6".into(), "Sonnet 4.6".into()),
        ];
        assert_eq!(
            pick_opusplan_id(&choices, false).as_deref(),
            Some("opusplan")
        );
        assert_eq!(
            pick_opusplan_id(&choices, true).as_deref(),
            Some("opusplan[1m]")
        );
    }

    #[test]
    fn picker_choices_exclude_opusplan() {
        let choices = vec![
            ("sonnet-4-6".into(), "Sonnet 4.6".into()),
            ("opusplan".into(), "Opus Plan Mode".into()),
            ("opus-5".into(), "Opus 5".into()),
        ];
        let filtered = model_picker_choices(&choices);
        assert_eq!(
            filtered
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            vec!["sonnet-4-6", "opus-5"]
        );
    }

    #[test]
    fn pick_falls_back_to_only_1m_variant() {
        let choices = vec![
            ("opusplan[1m]".into(), "Opus Plan Mode 1M".into()),
            ("sonnet-4-6".into(), "Sonnet 4.6".into()),
        ];
        assert_eq!(
            pick_opusplan_id(&choices, false).as_deref(),
            Some("opusplan[1m]")
        );
        assert_eq!(pick_opusplan_id(&[], true), None);
    }

    #[test]
    fn plan_mode_detected_from_legacy_modes() {
        use agent_client_protocol::schema::v1::{SessionMode, SessionModeState};
        let state = |current: &str| {
            Some(SessionModeState::new(
                current.to_owned(),
                vec![
                    SessionMode::new("code", "Code"),
                    SessionMode::new("plan", "Plan"),
                ],
            ))
        };
        assert!(current_mode_is_plan(&state("plan"), &None));
        assert!(!current_mode_is_plan(&state("code"), &None));
        assert!(!current_mode_is_plan(&None, &None));
    }

    #[test]
    fn prefs_keep_opusplan_when_resolved_away() {
        let mut prefs = AgentPrefs::default();
        prefs
            .config
            .insert("model".into(), AgentPrefValue::Value("opusplan".into()));
        assert!(prefs_want_opusplan(&prefs));
        prefs
            .config
            .insert("model".into(), AgentPrefValue::Value("sonnet-4-6".into()));
        assert!(!prefs_want_opusplan(&prefs));
    }
}

#[cfg(test)]
mod improve_prompt_tests {
    use super::{build_improve_prompt, improved_composer_content, scrub_improved_prompt};
    use gpui_kit::component::input::InlineToken;

    #[test]
    fn scrub_strips_fences_and_preamble() {
        assert_eq!(
            scrub_improved_prompt("```\nFix the overlay pushing chat\n```"),
            "Fix the overlay pushing chat"
        );
        assert_eq!(
            scrub_improved_prompt("Improved prompt: Make expand absolute over the transcript"),
            "Make expand absolute over the transcript"
        );
        assert_eq!(
            scrub_improved_prompt(
                "Here's an improved prompt:\nKeep attachments; rewrite text only"
            ),
            "Keep attachments; rewrite text only"
        );
        assert_eq!(
            scrub_improved_prompt("\"Tighten the error message\""),
            "Tighten the error message"
        );
        assert!(scrub_improved_prompt("   ").is_empty());
    }

    #[test]
    fn improve_prompt_asks_for_plain_rewrite() {
        let p = build_improve_prompt("fix overlay push chat");
        assert!(p.contains("Draft:\nfix overlay push chat"));
        assert!(p.contains("ONLY the improved prompt"));
        assert!(p.contains("do not invent"));
    }

    #[test]
    fn improved_content_keeps_inline_tokens() {
        let a = InlineToken::new("/ws/a.rs", "a.rs").with_label("a.rs");
        let b = InlineToken::new("/ws/b/", "b/").with_label("b/");
        let content = improved_composer_content("Please fix the overlay.", &[a.clone(), b.clone()]);
        assert_eq!(content.text().as_ref(), "a.rs b/ Please fix the overlay.");
        let tokens = content.tokens();
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].token(), &a);
        assert_eq!(tokens[1].token(), &b);
        assert_eq!(&content.text()[tokens[0].range()], "a.rs");
        assert_eq!(&content.text()[tokens[1].range()], "b/");
    }

    #[test]
    fn improved_content_without_tokens_is_plain() {
        let content = improved_composer_content("Tighten the error message", &[]);
        assert_eq!(content.text().as_ref(), "Tighten the error message");
        assert!(content.tokens().is_empty());
    }
}

/// OS notification + sound, only when Isengard is not the focused app.
fn alert_if_in_background(title: &str, body: &str, cx: &App) {
    if cx.active_window().is_some() {
        return;
    }
    // Clicking the notification brings the app back to the front.
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    crate::notify::alert(title, body, move |token| {
        let _ = tx.send(token);
    });
    cx.spawn(async move |cx| {
        if let Ok(token) = rx.await {
            cx.update(|cx| {
                if let Some(window) = cx.windows().first() {
                    let _ = window.update(cx, |_, window, _| {
                        crate::notify::raise(window, token.as_deref());
                    });
                }
            });
        }
    })
    .detach();
}
