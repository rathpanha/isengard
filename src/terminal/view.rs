//! Main terminal view component for GPUI.
//!
//! This module provides [`TerminalView`], the primary component for embedding terminals
//! in GPUI applications. It manages:
//!
//! - **I/O Streams**: Accepts arbitrary [`Read`]/[`Write`]
//!   streams, allowing integration with any PTY implementation
//! - **Event Handling**: Keyboard and mouse input, with configurable callbacks
//! - **Rendering**: Efficient canvas-based rendering via [`TerminalRenderer`]
//! - **Configuration**: Font, colors, dimensions, and padding via [`TerminalConfig`]
//!
//! # Architecture
//!
//! The terminal uses a push-based async I/O architecture:
//!
//! 1. A background thread reads bytes from the PTY stdout in 4KB chunks
//! 2. Bytes are sent through a [flume](https://docs.rs/flume) channel to an async task
//! 3. The async task processes bytes through the VTE parser and calls `cx.notify()`
//! 4. GPUI repaints the terminal with the updated grid
//!
//! This approach ensures the terminal only wakes when data arrives, avoiding polling.
//!
//! # Thread Safety
//!
//! - [`TerminalView`] itself is not `Send` (it contains GPUI handles)
//! - The stdin writer is wrapped in `Arc<parking_lot::Mutex<>>` for thread-safe writes
//! - Callbacks ([`ResizeCallback`], [`KeyHandler`]) must be `Send + Sync`
//!
//! # Example
//!
//! ```ignore
//! use gpui_kit::{Context, Edges, px};
//! use gpui_terminal::{ColorPalette, TerminalConfig, TerminalView};
//!
//! // In a GPUI window context:
//! let terminal = cx.new(|cx| {
//!     TerminalView::new(pty_writer, pty_reader, TerminalConfig::default(), cx)
//!         .with_resize_callback(move |cols, rows| {
//!             // Notify PTY of new dimensions
//!         })
//!         .with_exit_callback(|_, cx| {
//!             cx.quit();
//!         })
//! });
//!
//! // Focus the terminal to receive keyboard input
//! terminal.read(cx).focus_handle().focus(window);
//! ```

use crate::terminal::colors::ColorPalette;
use crate::terminal::event::{GpuiEventProxy, TerminalEvent};
use crate::terminal::input::keystroke_to_bytes;
use crate::terminal::links::{self, find_url_span_at};
use crate::terminal::mouse::{pixel_to_cell_and_side, scroll_report};
use crate::terminal::render::TerminalRenderer;
use crate::terminal::state::TerminalState;
use alacritty_terminal::grid::{Dimensions as _, Scroll};
use alacritty_terminal::index::{Column, Line, Point as AlacPoint};
use alacritty_terminal::selection::{
    Selection as AlacSelection, SelectionType as AlacSelectionType,
};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use gpui_kit::component::input::{Copy as EditCopy, Paste as EditPaste};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle};
use gpui_kit::{ClipboardItem, Edges, prelude::FluentBuilder as _, *};

use crate::ui::components::notify_success;
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

/// The key that answers cmd.exe's "Terminate batch job (Y/N)?" when `text` ends
/// with it. Takes the first letter of the prompt, so it works in any language
/// (`(J/N)?` in German).
fn batch_prompt_answer(text: &str) -> Option<u8> {
    use std::sync::LazyLock;
    static ANSI: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());
    static PROMPT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\(([A-Za-z])/[A-Za-z]\)\?\s*$").unwrap());
    let clean = ANSI.replace_all(text, "");
    let key = PROMPT.captures(&clean)?.get(1)?.as_str().as_bytes()[0];
    Some(key)
}

#[cfg(test)]
mod batch_prompt_tests {
    use super::batch_prompt_answer;

    #[test]
    fn answers_the_prompt_in_any_language() {
        assert_eq!(
            batch_prompt_answer("^C\r\nTerminate batch job (Y/N)? "),
            Some(b'Y')
        );
        assert_eq!(
            batch_prompt_answer("Batchvorgang abbrechen (J/N)?\x1b[0m"),
            Some(b'J')
        );
    }

    #[test]
    fn ignores_other_output() {
        assert_eq!(batch_prompt_answer("Started App in 3.2 seconds"), None);
        assert_eq!(batch_prompt_answer("Continue (y/n)? yes\r\n"), None);
    }
}

// The window `Root` binds Tab / Shift+Tab to focus traversal; these more
// specific `Terminal` bindings (see `app::actions::init`) keep them for the shell.
actions!(terminal, [SendTab, SendBackTab, SendInterrupt]);

/// Last painted content metrics for mouse hit-testing (window coords).
#[derive(Clone, Copy, Debug)]
struct TermHitLayout {
    origin: Point<Pixels>,
    cell_width: Pixels,
    cell_height: Pixels,
    cols: usize,
    rows: usize,
}

/// Upper bound for the PTY chunks merged into one terminal update.
const MAX_COALESCED_BYTES: usize = 256 * 1024;

/// Feeds Kit's `Scrollbar` from the alacritty grid: the scrollback above the
/// screen is the scrollable content, `display_offset` (lines up from the live
/// bottom) the position.
#[derive(Clone)]
struct TermScroll {
    term: Arc<Mutex<alacritty_terminal::Term<GpuiEventProxy>>>,
    layout: Arc<Mutex<Option<TermHitLayout>>>,
}

impl TermScroll {
    fn cell_height(&self) -> f32 {
        self.layout
            .lock()
            .map(|l| l.cell_height.into())
            .filter(|h: &f32| *h > 0.0)
            .unwrap_or(1.0)
    }
}

impl ScrollbarHandle for TermScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        let Some(l) = *self.layout.lock() else {
            return Bounds::default();
        };
        Bounds::new(
            l.origin,
            size(l.cell_width * l.cols as f32, l.cell_height * l.rows as f32),
        )
    }

    fn offset(&self) -> Point<Pixels> {
        let term = self.term.lock();
        let grid = term.grid();
        let lines_above = grid.history_size().saturating_sub(grid.display_offset());
        point(px(0.), px(-(lines_above as f32 * self.cell_height())))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut term = self.term.lock();
        let history = term.grid().history_size();
        let above = ((-f32::from(offset.y)) / self.cell_height())
            .round()
            .max(0.0) as usize;
        let target = history.saturating_sub(above.min(history));
        let current = term.grid().display_offset();
        term.scroll_display(Scroll::Delta(target as i32 - current as i32));
    }

    fn content_size(&self) -> Size<Pixels> {
        let history = self.term.lock().grid().history_size();
        let view = self.viewport_bounds().size;
        size(
            view.width,
            view.height + px(history as f32 * self.cell_height()),
        )
    }
}

/// Hovered hyperlink span for underline + pointer cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HoveredLink {
    /// `(line, start_col, end_col_exclusive)` per grid row; a URL soft-wrapped
    /// across rows has one segment per row.
    segments: Vec<(i32, usize, usize)>,
    url: String,
}

/// Configuration for terminal creation and runtime updates.
///
/// This struct defines the terminal's appearance and behavior, including
/// grid dimensions, font settings, scrollback buffer, and color scheme.
///
/// # Default Values
///
/// | Field | Default |
/// |-------|---------|
/// | `cols` | 80 |
/// | `rows` | 24 |
/// | `font_family` | "monospace" |
/// | `font_size` | 14px |
/// | `scrollback` | 10000 |
/// | `line_height_multiplier` | 1.0 |
/// | `padding` | 0px all sides |
/// | `colors` | Default palette |
///
/// # Example
///
/// ```ignore
/// use gpui_kit::{Edges, px};
/// use gpui_terminal::{ColorPalette, TerminalConfig};
///
/// let config = TerminalConfig {
///     cols: 120,
///     rows: 40,
///     font_family: "JetBrains Mono".into(),
///     font_size: px(13.0),
///     scrollback: 50000,
///     line_height_multiplier: 1.0,
///     padding: Edges::all(px(10.0)),
///     colors: ColorPalette::builder()
///         .background(0x1a, 0x1a, 0x1a)
///         .foreground(0xe0, 0xe0, 0xe0)
///         .build(),
/// };
/// ```
///
/// # Runtime Updates
///
/// Configuration can be updated at runtime via [`TerminalView::update_config`].
/// This is useful for implementing features like dynamic font sizing:
///
/// ```ignore
/// terminal.update(cx, |terminal, cx| {
///     let mut config = terminal.config().clone();
///     config.font_size += px(1.0);
///     terminal.update_config(config, cx);
/// });
/// ```
#[derive(Clone, Debug)]
pub struct TerminalConfig {
    /// Number of columns (character width) in the terminal
    pub cols: usize,

    /// Number of rows (lines) in the terminal
    pub rows: usize,

    /// Font family name (e.g., "Fira Code", "JetBrains Mono")
    pub font_family: String,

    /// Font size in pixels
    pub font_size: Pixels,

    /// Maximum number of scrollback lines to keep in history
    pub scrollback: usize,

    /// Multiplier for line height to accommodate tall glyphs (e.g., nerd fonts)
    /// Default is 1.0 (no extra height)
    pub line_height_multiplier: f32,

    /// Padding around the terminal content (top, right, bottom, left)
    /// The padding area renders with the terminal's background color
    pub padding: Edges<Pixels>,

    /// Draw a scrollbar over the right edge (drag to browse the scrollback).
    pub show_scrollbar: bool,

    /// Color palette for terminal colors (16 ANSI colors, 256 extended colors,
    /// foreground, background, and cursor colors)
    pub colors: ColorPalette,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            font_family: "monospace".into(),
            font_size: px(14.0),
            scrollback: 10000,
            line_height_multiplier: 1.0,
            padding: Edges::all(px(0.0)),
            show_scrollbar: false,
            colors: ColorPalette::default(),
        }
    }
}

/// Callback type for PTY resize notifications.
///
/// This callback is invoked when the terminal grid dimensions change,
/// typically due to window resizing. The callback receives the new
/// column and row counts.
///
/// # Arguments
///
/// * `cols` - New number of columns (characters wide)
/// * `rows` - New number of rows (lines tall)
///
/// # Thread Safety
///
/// This callback must be `Send + Sync` as it may be called from the render thread.
///
/// # Example
///
/// ```ignore
/// use portable_pty::PtySize;
///
/// let pty = Arc::new(Mutex::new(pty_master));
/// let pty_clone = pty.clone();
///
/// terminal.with_resize_callback(move |cols, rows| {
///     pty_clone.lock().resize(PtySize {
///         cols: cols as u16,
///         rows: rows as u16,
///         pixel_width: 0,
///         pixel_height: 0,
///     }).ok();
/// });
/// ```
pub type ResizeCallback = Box<dyn Fn(usize, usize) + Send + Sync>;

/// Callback type for key event interception.
///
/// This callback is invoked before the terminal processes a key event,
/// allowing you to intercept and handle specific key combinations.
///
/// # Arguments
///
/// * `event` - The key down event from GPUI
///
/// # Returns
///
/// * `true` - Consume the event (terminal will not process it)
/// * `false` - Let the terminal handle the event normally
///
/// # Thread Safety
///
/// This callback must be `Send + Sync`.
///
/// # Example
///
/// ```ignore
/// terminal.with_key_handler(|event| {
///     let keystroke = &event.keystroke;
///
///     // Intercept Ctrl++ for font size increase
///     if keystroke.modifiers.control && (keystroke.key == "+" || keystroke.key == "=") {
///         // Handle font size increase
///         return true; // Consume the event
///     }
///
///     // Intercept Ctrl+- for font size decrease
///     if keystroke.modifiers.control && keystroke.key == "-" {
///         // Handle font size decrease
///         return true;
///     }
///
///     false // Let terminal handle all other keys
/// });
/// ```
pub type KeyHandler = Box<dyn Fn(&KeyDownEvent) -> bool + Send + Sync>;

/// Callback for terminal bell events.
///
/// This callback is invoked when the terminal bell is triggered (BEL character,
/// ASCII 0x07), allowing you to play a sound or show a visual indicator.
///
/// # Arguments
///
/// * `window` - The GPUI window
/// * `cx` - The context for the TerminalView
///
/// # Example
///
/// ```ignore
/// terminal.with_bell_callback(|window, cx| {
///     // Option 1: Visual bell (flash the window or show an indicator)
///     // Option 2: Play a sound
///     // Option 3: Notify the user via system notification
/// });
/// ```
pub type BellCallback = Box<dyn Fn(&mut Window, &mut Context<TerminalView>)>;

/// Callback for terminal title changes.
///
/// This callback is invoked when the terminal title changes via escape sequences
/// (OSC 0, OSC 2), allowing you to update the window or tab title.
///
/// # Arguments
///
/// * `window` - The GPUI window
/// * `cx` - The context for the TerminalView
/// * `title` - The new title string
///
/// # Example
///
/// ```ignore
/// terminal.with_title_callback(|window, cx, title| {
///     // Update the window title
///     // Or update a tab label in a tabbed interface
///     println!("Terminal title changed to: {}", title);
/// });
/// ```
pub type TitleCallback = Box<dyn Fn(&mut Window, &mut Context<TerminalView>, &str)>;

/// Callback for clipboard store requests.
///
/// This callback is invoked when the terminal wants to store data to the clipboard
/// via OSC 52 escape sequence. Applications like tmux and vim can use this to
/// copy text to the system clipboard.
///
/// # Arguments
///
/// * `window` - The GPUI window
/// * `cx` - The context for the TerminalView
/// * `text` - The text to store in the clipboard
///
/// # Example
///
/// ```ignore
/// use gpui_terminal::Clipboard;
///
/// terminal.with_clipboard_store_callback(|window, cx, text| {
///     if let Ok(mut clipboard) = Clipboard::new() {
///         clipboard.copy(text).ok();
///     }
/// });
/// ```
pub type ClipboardStoreCallback = Box<dyn Fn(&mut Window, &mut Context<TerminalView>, &str)>;

/// Callback for terminal exit events.
///
/// This callback is invoked when the terminal process exits (e.g., shell exits,
/// process terminates). This is detected when the PTY reader reaches EOF.
///
/// # Arguments
///
/// * `window` - The GPUI window
/// * `cx` - The context for the TerminalView
///
/// # Example
///
/// ```ignore
/// terminal.with_exit_callback(|window, cx| {
///     // Option 1: Quit the application
///     cx.quit();
///
///     // Option 2: Close this terminal tab/pane
///     // terminal_manager.close_terminal(terminal_id);
///
///     // Option 3: Show an exit message
///     // show_notification("Terminal exited");
/// });
/// ```
pub type ExitCallback = Box<dyn Fn(&mut Window, &mut Context<TerminalView>)>;
type OutputTap = Box<dyn FnMut(&[u8], &mut Context<TerminalView>)>;
type ClosedTap = Box<dyn Fn(&mut Context<TerminalView>)>;

/// The main terminal view component for GPUI applications.
///
/// `TerminalView` is a GPUI entity that implements the [`Render`] trait,
/// providing a complete terminal emulator that can be embedded in any GPUI application.
///
/// # Responsibilities
///
/// - **Terminal State**: Manages the grid, cursor, and colors via [`TerminalState`]
/// - **I/O Streams**: Reads from PTY stdout and writes to PTY stdin
/// - **Event Handling**: Processes keyboard, mouse, and resize events
/// - **Rendering**: Paints text, backgrounds, and cursor via [`TerminalRenderer`]
/// - **Callbacks**: Dispatches events to user-provided callbacks
///
/// # Creating a Terminal
///
/// Use [`TerminalView::new`] within a GPUI entity context:
///
/// ```ignore
/// let terminal = cx.new(|cx| {
///     TerminalView::new(writer, reader, config, cx)
///         .with_resize_callback(resize_callback)
///         .with_exit_callback(|_, cx| cx.quit())
/// });
/// ```
///
/// # Focus
///
/// The terminal must be focused to receive keyboard input:
///
/// ```ignore
/// terminal.read(cx).focus_handle().focus(window);
/// ```
///
/// # Callbacks
///
/// Configure behavior through builder methods:
///
/// - [`with_resize_callback`](Self::with_resize_callback) - PTY size changes
/// - [`with_exit_callback`](Self::with_exit_callback) - Process exit
/// - [`with_key_handler`](Self::with_key_handler) - Key event interception
/// - [`with_bell_callback`](Self::with_bell_callback) - Terminal bell
/// - [`with_title_callback`](Self::with_title_callback) - Title changes
/// - [`with_clipboard_store_callback`](Self::with_clipboard_store_callback) - Clipboard writes
///
/// # Thread Safety
///
/// `TerminalView` is not `Send` as it contains GPUI handles. The stdin writer
/// is internally wrapped in `Arc<parking_lot::Mutex<>>` for safe concurrent access.
pub struct TerminalView {
    /// The terminal state managing the grid and VTE parser
    state: TerminalState,

    /// The renderer for drawing terminal content
    renderer: TerminalRenderer,

    /// Focus handle for keyboard event handling
    focus_handle: FocusHandle,

    /// Writer for sending input to the terminal process
    stdin_writer: Arc<parking_lot::Mutex<Box<dyn Write + Send>>>,

    /// Receiver for terminal events from the event proxy
    event_rx: mpsc::Receiver<TerminalEvent>,

    /// Configuration used to create this terminal
    config: TerminalConfig,

    /// Async task that reads bytes and notifies the view (push-based)
    #[allow(dead_code)]
    _reader_task: Task<()>,

    /// Set by [`Self::interrupt`]: answer cmd.exe's batch-job prompt (Windows).
    answer_prompts: Arc<AtomicBool>,

    /// Callback to notify the PTY about size changes
    resize_callback: Option<Arc<ResizeCallback>>,

    /// Optional callback to intercept key events before terminal processing
    key_handler: Option<Arc<KeyHandler>>,

    /// Callback for terminal bell events
    bell_callback: Option<BellCallback>,

    /// Callback for terminal title changes
    title_callback: Option<TitleCallback>,

    /// Callback for clipboard store requests
    clipboard_store_callback: Option<ClipboardStoreCallback>,

    /// Callback for terminal exit events
    exit_callback: Option<ExitCallback>,
    /// Sees every chunk of program output (after it reached the terminal state).
    output_tap: Option<OutputTap>,
    /// Runs when the program's output ends (the process exited).
    closed_tap: Option<ClosedTap>,
    /// Play the failure sound when a shell command fails (live setting; `None`: never).
    failure_sound: Option<Arc<AtomicBool>>,

    /// Content metrics from the last paint (for mouse → cell).
    hit_layout: Arc<Mutex<Option<TermHitLayout>>>,

    /// True while the left button is held for a drag selection.
    selecting: bool,

    /// URL under the mouse (underline + pointing-hand cursor).
    hovered_link: Option<HoveredLink>,

    /// Sub-line wheel/trackpad remainder, in pixels.
    scroll_px: f32,
}

impl TerminalView {
    /// Create a new terminal with provided I/O streams.
    ///
    /// This method initializes a new terminal emulator with the given stdin writer
    /// and stdout reader. It spawns a background task to read from stdout and
    /// process incoming bytes through the VTE parser.
    ///
    /// # Arguments
    ///
    /// * `stdin_writer` - Writer for sending input bytes to the terminal process
    /// * `stdout_reader` - Reader for receiving output bytes from the terminal process
    /// * `config` - Terminal configuration (dimensions, font, etc.)
    /// * `cx` - GPUI context for this view
    ///
    /// # Returns
    ///
    /// A new `TerminalView` instance ready to be rendered.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // In a GPUI window context:
    /// let terminal = cx.new(|cx| {
    ///     TerminalView::new(stdin_writer, stdout_reader, TerminalConfig::default(), cx)
    /// });
    /// ```
    pub fn new<W, R>(
        stdin_writer: W,
        stdout_reader: R,
        config: TerminalConfig,
        cx: &mut Context<Self>,
    ) -> Self
    where
        W: Write + Send + 'static,
        R: Read + Send + 'static,
    {
        // Create event channel for terminal events
        let (event_tx, event_rx) = mpsc::channel();

        // Clone event_tx for the reader task to send Exit event when PTY closes
        let exit_event_tx = event_tx.clone();

        // Create renderer with font settings and color palette
        let renderer = TerminalRenderer::new(
            config.font_family.clone(),
            config.font_size,
            config.line_height_multiplier,
            config.colors.clone(),
        );

        // Create focus handle
        let focus_handle = cx.focus_handle();

        // Wrap stdin writer in Arc<Mutex> for thread-safe access
        let stdin_writer = Arc::new(parking_lot::Mutex::new(
            Box::new(stdin_writer) as Box<dyn Write + Send>
        ));

        // Create event proxy for alacritty (it answers terminal queries on stdin)
        let event_proxy = GpuiEventProxy::new(event_tx).with_pty_writer(stdin_writer.clone());

        // Create terminal state
        let state = TerminalState::new(config.cols, config.rows, event_proxy);

        // Create async channel for bytes (push-based notification)
        // Using flume instead of smol::channel because flume is executor-agnostic
        // and properly wakes GPUI's async executor when data arrives
        let (bytes_tx, bytes_rx) = flume::unbounded::<Vec<u8>>();

        // Spawn background thread to read from stdout
        // This thread sends bytes through the async channel
        thread::spawn(move || {
            Self::read_stdout_blocking(stdout_reader, bytes_tx);
        });

        // Spawn async task that awaits on the channel and notifies the view
        // This is push-based: the task blocks until bytes arrive, then immediately notifies
        let answer_prompts = Arc::new(AtomicBool::new(false));
        let (prompt_flag, prompt_writer) = (answer_prompts.clone(), stdin_writer.clone());
        let reader_task = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut prompt_tail = String::new();
            let mut marks = super::shell_marks::ShellMarks::default();
            loop {
                // Wait for bytes from the background reader (blocks until data arrives)
                match next_bytes(&bytes_rx, cx).await {
                    Ok(mut bytes) => {
                        // Chatty program: take what is already queued so one
                        // repaint covers it (a notify per 4 KB read otherwise).
                        while bytes.len() < MAX_COALESCED_BYTES
                            && let Ok(more) = bytes_rx.try_recv()
                        {
                            bytes.extend_from_slice(&more);
                        }
                        // After a Stop: answer cmd.exe's "Terminate batch job (Y/N)?"
                        // whenever it shows up (however late the program shuts down).
                        if cfg!(windows) && prompt_flag.load(Ordering::Relaxed) {
                            prompt_tail.push_str(&String::from_utf8_lossy(&bytes));
                            if let Some(key) = batch_prompt_answer(&prompt_tail) {
                                let mut writer = prompt_writer.lock();
                                let _ = writer.write_all(&[key, b'\r']);
                                let _ = writer.flush();
                                prompt_tail.clear();
                            } else if prompt_tail.len() > 512 {
                                let mut cut = prompt_tail.len() - 256;
                                while !prompt_tail.is_char_boundary(cut) {
                                    cut += 1;
                                }
                                prompt_tail.drain(..cut);
                            }
                        }
                        // Our shell hooks mark where a command ends and how.
                        let failed = marks.feed(&bytes).is_some();
                        // Process bytes and notify the view
                        let result = this.update(cx, |view: &mut Self, cx: &mut Context<Self>| {
                            if failed
                                && view
                                    .failure_sound
                                    .as_ref()
                                    .is_some_and(|on| on.load(Ordering::Relaxed))
                            {
                                crate::notify::play_failure_sound();
                            }
                            view.state.process_bytes(&bytes);
                            if let Some(tap) = view.output_tap.as_mut() {
                                tap(&bytes, cx);
                            }
                            cx.notify();
                        });
                        if result.is_err() {
                            // View was dropped, exit
                            break;
                        }
                    }
                    Err(_) => {
                        // Channel closed - PTY has finished, send Exit event
                        let _ = exit_event_tx.send(TerminalEvent::Exit);
                        // Notify view to process the Exit event
                        let _ = this.update(cx, |view, cx: &mut Context<Self>| {
                            if let Some(tap) = view.closed_tap.as_ref() {
                                tap(cx);
                            }
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        });

        Self {
            state,
            renderer,
            focus_handle,
            stdin_writer,
            event_rx,
            config,
            _reader_task: reader_task,
            answer_prompts,
            resize_callback: None,
            key_handler: None,
            bell_callback: None,
            title_callback: None,
            clipboard_store_callback: None,
            exit_callback: None,
            output_tap: None,
            closed_tap: None,
            failure_sound: None,
            hit_layout: Arc::new(Mutex::new(None)),
            selecting: false,
            hovered_link: None,
            scroll_px: 0.0,
        }
    }

    /// Set a callback to be invoked when the terminal is resized.
    ///
    /// This callback should resize the underlying PTY to match the new dimensions.
    /// The callback receives (cols, rows) as arguments.
    ///
    /// # Arguments
    ///
    /// * `callback` - A function that will be called with (cols, rows) on resize
    pub fn with_resize_callback(
        mut self,
        callback: impl Fn(usize, usize) + Send + Sync + 'static,
    ) -> Self {
        self.resize_callback = Some(Arc::new(Box::new(callback)));
        self
    }

    /// Set a callback to intercept key events before terminal processing.
    ///
    /// The callback receives the key event and should return `true` to consume
    /// the event (prevent the terminal from processing it), or `false` to allow
    /// normal terminal processing.
    ///
    /// # Arguments
    ///
    /// * `handler` - A function that receives key events and returns whether to consume them
    ///
    /// # Example
    ///
    /// ```ignore
    /// terminal.with_key_handler(|event| {
    ///     // Handle Ctrl++ to increase font size
    ///     if event.keystroke.modifiers.control && event.keystroke.key == "+" {
    ///         // Handle the event
    ///         return true; // Consume the event
    ///     }
    ///     false // Let terminal handle it
    /// })
    /// ```
    pub fn with_key_handler(
        mut self,
        handler: impl Fn(&KeyDownEvent) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.key_handler = Some(Arc::new(Box::new(handler)));
        self
    }

    /// Set a callback to be invoked when the terminal bell is triggered.
    ///
    /// The callback receives a mutable reference to the window and context,
    /// allowing you to play a sound or show a visual indicator.
    ///
    /// # Arguments
    ///
    /// * `callback` - A function that will be called when the bell is triggered
    ///
    /// # Example
    ///
    /// ```ignore
    /// terminal.with_bell_callback(|window, cx| {
    ///     // Play a sound or flash the screen
    /// })
    /// ```
    pub fn with_bell_callback(
        mut self,
        callback: impl Fn(&mut Window, &mut Context<TerminalView>) + 'static,
    ) -> Self {
        self.bell_callback = Some(Box::new(callback));
        self
    }

    /// Set a callback to be invoked when the terminal title changes.
    ///
    /// The callback receives a mutable reference to the window and context,
    /// along with the new title string.
    ///
    /// # Arguments
    ///
    /// * `callback` - A function that will be called with the new title
    ///
    /// # Example
    ///
    /// ```ignore
    /// terminal.with_title_callback(|window, cx, title| {
    ///     // Update window title or tab title
    /// })
    /// ```
    pub fn with_title_callback(
        mut self,
        callback: impl Fn(&mut Window, &mut Context<TerminalView>, &str) + 'static,
    ) -> Self {
        self.title_callback = Some(Box::new(callback));
        self
    }

    /// Set a callback to be invoked when the terminal wants to store data to the clipboard.
    ///
    /// The callback receives a mutable reference to the window and context,
    /// along with the text to store. This is typically triggered by OSC 52 escape sequences.
    ///
    /// # Arguments
    ///
    /// * `callback` - A function that will be called with the text to store
    ///
    /// # Example
    ///
    /// ```ignore
    /// terminal.with_clipboard_store_callback(|window, cx, text| {
    ///     // Store text to system clipboard
    /// })
    /// ```
    pub fn with_clipboard_store_callback(
        mut self,
        callback: impl Fn(&mut Window, &mut Context<TerminalView>, &str) + 'static,
    ) -> Self {
        self.clipboard_store_callback = Some(Box::new(callback));
        self
    }

    /// Set a callback to be invoked when the terminal process exits.
    ///
    /// The callback receives a mutable reference to the window and context,
    /// allowing you to close the terminal view or show an exit message.
    ///
    /// # Arguments
    ///
    /// * `callback` - A function that will be called when the process exits
    ///
    /// # Example
    ///
    /// ```ignore
    /// terminal.with_exit_callback(|window, cx| {
    ///     // Close the terminal tab or show exit message
    /// })
    /// ```
    /// Play the failure sound when a command in this shell fails, while `flag` is set.
    pub fn with_failure_sound(mut self, flag: Arc<AtomicBool>) -> Self {
        self.failure_sound = Some(flag);
        self
    }

    /// Observe program output and its end (task tabs: port detection, "running" state).
    pub fn with_taps(
        mut self,
        output: impl FnMut(&[u8], &mut Context<TerminalView>) + 'static,
        closed: impl Fn(&mut Context<TerminalView>) + 'static,
    ) -> Self {
        self.output_tap = Some(Box::new(output));
        self.closed_tap = Some(Box::new(closed));
        self
    }

    pub fn with_exit_callback(
        mut self,
        callback: impl Fn(&mut Window, &mut Context<TerminalView>) + 'static,
    ) -> Self {
        self.exit_callback = Some(Box::new(callback));
        self
    }

    /// Background thread that reads from stdout.
    ///
    /// This function runs in a background thread, continuously reading bytes
    /// from the stdout reader and sending them through the async channel.
    /// The async channel allows the main async task to be woken up immediately
    /// when data arrives (push-based).
    fn read_stdout_blocking<R: Read + Send + 'static>(
        mut stdout_reader: R,
        bytes_tx: flume::Sender<Vec<u8>>,
    ) {
        let mut buffer = [0u8; 4096];

        loop {
            match stdout_reader.read(&mut buffer) {
                Ok(0) => {
                    // EOF - channel will be dropped, signaling completion
                    break;
                }
                Ok(n) => {
                    // Send bytes to the async task
                    let bytes = buffer[..n].to_vec();
                    if bytes_tx.send(bytes).is_err() {
                        break; // Channel closed
                    }
                }
                Err(_) => {
                    // Read error
                    break;
                }
            }
        }
    }

    /// Handle keyboard input events.
    ///
    /// Converts GPUI keystrokes to terminal escape sequences and writes them
    /// to the stdin writer. If a key handler is set and returns true, the event
    /// is consumed and not sent to the terminal.
    ///
    /// Copy/paste follow OS terminal chords: macOS `⌘C`/`⌘V`, Linux/Windows
    /// `Ctrl+Shift+C`/`Ctrl+Shift+V`. Plain Ctrl+C still reaches the PTY.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Check if key handler wants to consume this event
        if let Some(ref handler) = self.key_handler
            && handler(event)
        {
            return; // Event consumed by handler
        }

        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if links::is_copy_shortcut(mods, key) {
            if self.copy_selection(window, cx) {
                return;
            }
            // macOS ⌘C with no selection: do not send to PTY.
            #[cfg(target_os = "macos")]
            return;
        }

        if links::is_paste_shortcut(mods, key) {
            self.paste_clipboard(cx);
            return;
        }

        if mods.shift
            && matches!(key, "pageup" | "pagedown")
            && !self.state.mode().contains(TermMode::ALT_SCREEN)
        {
            let scroll = if key == "pageup" {
                Scroll::PageUp
            } else {
                Scroll::PageDown
            };
            self.state.with_term_mut(|term| term.scroll_display(scroll));
            cx.notify();
            return;
        }

        if let Some(bytes) = keystroke_to_bytes(&event.keystroke, self.state.mode()) {
            self.send_bytes(&bytes, cx);
        }
    }

    fn send_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.scroll_to_bottom(cx);
        let mut writer = self.stdin_writer.lock();
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);

        // Right-click opens the context menu — do not replace the selection
        // (Add Selection to Agent needs it, and the highlight should stay).
        if event.button != MouseButton::Left {
            cx.notify();
            return;
        }

        let Some((point, side)) = self.hit_test(event.position) else {
            cx.notify();
            return;
        };

        // Ctrl/Cmd+click opens a URL under the cursor when present.
        if event.modifiers.secondary()
            && let Some(link) = self.link_at(point)
        {
            if let Err(err) = links::open_url(&link.url) {
                log::warn!("terminal: open URL failed: {err}");
            }
            cx.notify();
            return;
        }

        let ty = match event.click_count {
            2 => AlacSelectionType::Semantic,
            n if n >= 3 => AlacSelectionType::Lines,
            _ => AlacSelectionType::Simple,
        };

        self.state.with_term_mut(|term| {
            term.selection = Some(AlacSelection::new(ty, point, side));
        });
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if let Some((point, side)) = self.hit_test(event.position) {
            self.state.with_term_mut(|term| {
                if let Some(selection) = term.selection.as_mut() {
                    selection.update(point, side);
                }
            });
        }
        self.selecting = false;
        // Seed the primary selection (middle-click paste on Linux/X11).
        // GPUI only exposes write_to_primary on linux/freebsd.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(text) = self.selection_text()
            && !text.is_empty()
        {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            if let Some((point, side)) = self.hit_test(event.position) {
                self.state.with_term_mut(|term| {
                    if let Some(selection) = term.selection.as_mut() {
                        selection.update(point, side);
                    }
                });
            }
            cx.notify();
            return;
        }

        let next_hover = self
            .hit_test(event.position)
            .and_then(|(point, _)| self.link_at(point));
        if next_hover != self.hovered_link {
            self.hovered_link = next_hover;
            cx.notify();
        }
    }

    fn hit_test(
        &self,
        position: Point<Pixels>,
    ) -> Option<(AlacPoint, alacritty_terminal::index::Side)> {
        let layout = (*self.hit_layout.lock())?;
        let (mut point, side) = pixel_to_cell_and_side(
            position,
            layout.origin,
            layout.cell_width,
            layout.cell_height,
            layout.cols,
            layout.rows,
        )?;
        // Viewport row -> grid line (negative lines are scrollback).
        let offset = self.state.with_term(|term| term.grid().display_offset()) as i32;
        point.line = Line(point.line.0 - offset);
        Some((point, side))
    }

    fn link_at(&self, point: AlacPoint) -> Option<HoveredLink> {
        self.state.with_term(|term| {
            let grid = term.grid();
            let cell = &grid[point];
            if let Some(link) = cell.hyperlink() {
                let uri = link.uri().to_string();
                let cols = grid.columns();
                let mut start = point.column.0;
                while start > 0 {
                    let prev = &grid[AlacPoint::new(point.line, Column(start - 1))];
                    if prev.hyperlink().is_some_and(|h| h.uri() == uri) {
                        start -= 1;
                    } else {
                        break;
                    }
                }
                let mut end = point.column.0 + 1;
                while end < cols {
                    let next = &grid[AlacPoint::new(point.line, Column(end))];
                    if next.hyperlink().is_some_and(|h| h.uri() == uri) {
                        end += 1;
                    } else {
                        break;
                    }
                }
                return Some(HoveredLink {
                    segments: vec![(point.line.0, start, end)],
                    url: uri,
                });
            }
            // Join soft-wrapped rows so a URL broken by the terminal width is
            // detected as one link.
            let cols = grid.columns();
            let wraps = |line: Line| {
                grid[AlacPoint::new(line, Column(cols - 1))]
                    .flags
                    .contains(Flags::WRAPLINE)
            };
            let mut first = point.line;
            while first > grid.topmost_line() && wraps(first - 1) {
                first -= 1;
            }
            let mut last = point.line;
            while last < grid.bottommost_line() && wraps(last) {
                last += 1;
            }
            let mut text = String::with_capacity(cols * ((last.0 - first.0) as usize + 1));
            for l in first.0..=last.0 {
                for col in 0..cols {
                    text.push(grid[AlacPoint::new(Line(l), Column(col))].c);
                }
            }
            let idx = (point.line.0 - first.0) as usize * cols + point.column.0;
            find_url_span_at(&text, idx).map(|(start, end, url)| {
                let mut segments = Vec::new();
                for row in start / cols..=(end - 1) / cols {
                    let from = start.max(row * cols) - row * cols;
                    let to = end.min((row + 1) * cols) - row * cols;
                    segments.push((first.0 + row as i32, from, to));
                }
                HoveredLink {
                    segments,
                    url: url.to_string(),
                }
            })
        })
    }

    /// Selected terminal text, if any (for copy / Add Selection to Agent).
    pub fn selection_text(&self) -> Option<String> {
        self.state.with_term(|term| term.selection_to_string())
    }

    /// Copy selection to the system clipboard. Returns true if text was copied.
    fn copy_selection(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.selection_text() {
            Some(text) if !text.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                notify_success("Copied", window, cx);
                true
            }
            _ => false,
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        self.paste_text(&text, cx);
    }

    /// Types `text` at the prompt without running it (no trailing newline).
    /// Ctrl+C: the PTY's line discipline turns it into SIGINT for the foreground job.
    pub fn interrupt(&mut self) {
        let _ = self.stdin_writer.lock().write_all(b"\x03");
        // Windows: cmd.exe asks "Terminate batch job (Y/N)?" for every .cmd / .bat
        // that is running (our task script, `mvn.cmd`, `gradlew.bat`) and waits
        // for a key, so a stop would hang on that prompt. The reader task answers
        // each prompt as it appears (nested batch files ask one after another).
        self.answer_prompts.store(true, Ordering::Relaxed);
    }

    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.paste_text(text, cx);
    }

    /// Test: the Enter key (a paste alone never runs the line).
    #[cfg(test)]
    pub fn press_enter_for_test(&self) {
        let mut writer = self.stdin_writer.lock();
        let _ = writer.write_all(b"\r");
        let _ = writer.flush();
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.clear_selection(cx);
        self.scroll_to_bottom(cx);
        // Terminals expect CR; keep bracketed-paste wrapper when the app asked for it.
        let normalized = text.replace("\r\n", "\n").replace('\n', "\r");
        let bracketed = self.state.mode().contains(TermMode::BRACKETED_PASTE);
        let mut writer = self.stdin_writer.lock();
        if bracketed {
            let _ = writer.write_all(b"\x1b[200~");
            let _ = writer.write_all(normalized.as_bytes());
            let _ = writer.write_all(b"\x1b[201~");
        } else {
            let _ = writer.write_all(normalized.as_bytes());
        }
        let _ = writer.flush();
    }

    fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        let moved = self.state.with_term_mut(|term| {
            let was = term.grid().display_offset();
            term.scroll_display(Scroll::Bottom);
            was != 0
        });
        if moved {
            cx.notify();
        }
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        let cleared = self
            .state
            .with_term_mut(|term| term.selection.take().is_some());
        if cleared {
            cx.notify();
        }
    }

    /// Handle scroll events.
    ///
    /// Apps that grab the mouse or use the alternate screen (vim, less, htop)
    /// get wheel reports / arrow keys; otherwise the view scrolls the
    /// scrollback history.
    fn on_scroll(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = *self.hit_layout.lock() else {
            return;
        };
        let cell_h: f32 = layout.cell_height.into();
        if cell_h <= 0.0 {
            return;
        }
        let dy: f32 = event.delta.pixel_delta(layout.cell_height).y.into();
        self.scroll_px += dy;
        let lines = (self.scroll_px / cell_h).trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_px -= lines as f32 * cell_h;

        let mode = self.state.mode();
        if let Some(bytes) = self.wheel_bytes(lines, event.position, mode) {
            let mut writer = self.stdin_writer.lock();
            let _ = writer.write_all(&bytes);
            let _ = writer.flush();
            return;
        }

        self.state
            .with_term_mut(|term| term.scroll_display(Scroll::Delta(lines)));
        cx.notify();
    }

    fn wheel_bytes(&self, lines: i32, position: Point<Pixels>, mode: TermMode) -> Option<Vec<u8>> {
        let point = self
            .hit_test(position)
            .map(|(p, _)| p)
            .unwrap_or_else(|| AlacPoint::new(Line(0), Column(0)));
        scroll_report(lines, point, 0, mode)
    }

    /// Process pending terminal events.
    ///
    /// This method drains all available events from the event receiver
    /// and handles them appropriately. Note: bytes are processed in the
    /// async reader task, not here.
    fn process_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Process terminal events (from alacritty event proxy)
        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                TerminalEvent::Wakeup => {
                    // Terminal has new content - already handled by async task
                }
                TerminalEvent::Bell => {
                    if let Some(ref callback) = self.bell_callback {
                        callback(window, cx);
                    }
                }
                TerminalEvent::Title(title) => {
                    if let Some(ref callback) = self.title_callback {
                        callback(window, cx, &title);
                    }
                }
                TerminalEvent::ClipboardStore(text) => {
                    if let Some(ref callback) = self.clipboard_store_callback {
                        callback(window, cx, &text);
                    } else {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                TerminalEvent::ClipboardLoad => {
                    // OSC 52 clipboard load — paste into the PTY.
                    self.paste_clipboard(cx);
                }
                TerminalEvent::Exit => {
                    if let Some(ref callback) = self.exit_callback {
                        callback(window, cx);
                    }
                }
            }
        }
    }

    /// Get the current terminal dimensions.
    ///
    /// # Returns
    ///
    /// A tuple of (columns, rows).
    pub fn dimensions(&self) -> (usize, usize) {
        (self.state.cols(), self.state.rows())
    }

    /// Resize the terminal to new dimensions.
    ///
    /// This method should be called when the terminal view size changes.
    /// It updates the internal grid and notifies the terminal process of the new size.
    ///
    /// # Arguments
    ///
    /// * `cols` - New number of columns
    /// * `rows` - New number of rows
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.state.resize(cols, rows);
    }

    /// Get the current terminal configuration.
    ///
    /// # Returns
    ///
    /// A reference to the current configuration.
    pub fn config(&self) -> &TerminalConfig {
        &self.config
    }

    /// Get the focus handle for this terminal view.
    ///
    /// # Returns
    ///
    /// A reference to the focus handle.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Update the terminal configuration.
    ///
    /// This method updates the terminal's configuration, including font settings,
    /// padding, and color palette. Changes take effect on the next render.
    ///
    /// # Arguments
    ///
    /// * `config` - The new configuration to apply
    /// * `cx` - The context for triggering a repaint
    pub fn update_config(&mut self, config: TerminalConfig, cx: &mut Context<Self>) {
        // Update renderer with new font settings and palette
        self.renderer.font_family = config.font_family.clone();
        self.renderer.font_size = config.font_size;
        self.renderer.line_height_multiplier = config.line_height_multiplier;
        self.renderer.palette = config.colors.clone();

        // Store the new config
        self.config = config;

        // Trigger a repaint - cell dimensions will be recalculated via measure_cell()
        cx.notify();
    }

    /// Calculate terminal dimensions from pixel bounds and cell size.
    ///
    /// Helper method to determine how many columns and rows fit in the given bounds.
    #[allow(dead_code)]
    fn calculate_dimensions(&self, bounds: Bounds<Pixels>) -> (usize, usize) {
        let width_f32: f32 = bounds.size.width.into();
        let height_f32: f32 = bounds.size.height.into();
        let cell_width_f32: f32 = self.renderer.cell_width.into();
        let cell_height_f32: f32 = self.renderer.cell_height.into();

        let cols = ((width_f32 / cell_width_f32) as usize).max(1);
        let rows = ((height_f32 / cell_height_f32) as usize).max(1);
        (cols, rows)
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Process any pending events
        self.process_events(window, cx);

        // Get terminal state and renderer for rendering
        let state_arc = self.state.term_arc();
        let renderer = self.renderer.clone();
        let resize_callback = self.resize_callback.clone();
        let padding = self.config.padding;
        let hit_layout = self.hit_layout.clone();
        let hovered_link = self
            .hovered_link
            .as_ref()
            .map(|link| link.segments.clone())
            .unwrap_or_default();
        let over_link = self.hovered_link.is_some();
        let scrollbar = self.config.show_scrollbar.then(|| TermScroll {
            term: state_arc.clone(),
            layout: hit_layout.clone(),
        });

        div()
            .id("terminal-view")
            .relative()
            .key_context("Terminal")
            .size_full()
            .bg(rgb(0x1e1e1e))
            .track_focus(&self.focus_handle)
            .when(over_link, |this| this.cursor_pointer())
            .on_action(cx.listener(|this, _: &EditPaste, _, cx| {
                this.paste_clipboard(cx);
            }))
            .on_action(cx.listener(|this, _: &EditCopy, window, cx| {
                this.copy_selection(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SendTab, _, cx| this.send_bytes(b"\t", cx)))
            .on_action(cx.listener(|this, _: &SendBackTab, _, cx| this.send_bytes(b"\x1b[Z", cx)))
            .on_action(cx.listener(|this, _: &SendInterrupt, _, cx| this.send_bytes(&[0x03], cx)))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .context_menu(|menu, _, _| {
                menu.menu("Copy", Box::new(EditCopy))
                    .menu("Paste", Box::new(EditPaste))
                    .separator()
                    .menu(
                        "Add Selection to Agent",
                        Box::new(crate::app::AddSelectionToAgent),
                    )
            })
            .child(
                canvas(
                    move |bounds, _window, _cx| bounds,
                    move |bounds, _, window, cx| {
                        use alacritty_terminal::grid::Dimensions;

                        // Measure actual cell dimensions from the font
                        let mut measured_renderer = renderer.clone();
                        measured_renderer.measure_cell(window);

                        // Calculate available space after padding
                        let available_width: f32 =
                            (bounds.size.width - padding.left - padding.right).into();
                        let available_height: f32 =
                            (bounds.size.height - padding.top - padding.bottom).into();
                        let cell_width_f32: f32 = measured_renderer.cell_width.into();
                        let cell_height_f32: f32 = measured_renderer.cell_height.into();

                        let cols = ((available_width / cell_width_f32) as usize).max(1);
                        let rows = ((available_height / cell_height_f32) as usize).max(1);

                        *hit_layout.lock() = Some(TermHitLayout {
                            origin: Point {
                                x: bounds.origin.x + padding.left,
                                y: bounds.origin.y + padding.top,
                            },
                            cell_width: measured_renderer.cell_width,
                            cell_height: measured_renderer.cell_height,
                            cols,
                            rows,
                        });

                        // Helper struct implementing Dimensions for resize
                        struct TermSize {
                            cols: usize,
                            rows: usize,
                        }
                        impl Dimensions for TermSize {
                            fn total_lines(&self) -> usize {
                                self.rows
                            }
                            fn screen_lines(&self) -> usize {
                                self.rows
                            }
                            fn columns(&self) -> usize {
                                self.cols
                            }
                            fn last_column(&self) -> alacritty_terminal::index::Column {
                                alacritty_terminal::index::Column(self.cols.saturating_sub(1))
                            }
                            fn bottommost_line(&self) -> alacritty_terminal::index::Line {
                                alacritty_terminal::index::Line(self.rows as i32 - 1)
                            }
                            fn topmost_line(&self) -> alacritty_terminal::index::Line {
                                alacritty_terminal::index::Line(0)
                            }
                        }

                        // Resize terminal if dimensions changed
                        let mut term = state_arc.lock();
                        let current_cols = term.columns();
                        let current_rows = term.screen_lines();
                        if cols != current_cols || rows != current_rows {
                            // Notify the PTY about the resize
                            if let Some(ref callback) = resize_callback {
                                callback(cols, rows);
                            }
                            term.resize(TermSize { cols, rows });
                        }

                        // Paint the terminal with measured dimensions
                        measured_renderer.paint(bounds, padding, &term, hovered_link, window, cx);
                    },
                )
                .size_full(),
            )
            .children(scrollbar.map(|handle| {
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(16.))
                    .child(
                        Scrollbar::vertical(&handle)
                            .viewport_from_layout()
                            .id("terminal-scrollbar"),
                    )
            }))
    }
}

// Tests are omitted due to macro expansion issues with the test attribute
// in this configuration. Integration tests can be added separately.

#[cfg(not(test))]
async fn next_bytes(
    rx: &flume::Receiver<Vec<u8>>,
    _: &mut AsyncApp,
) -> Result<Vec<u8>, flume::RecvError> {
    rx.recv_async().await
}

/// GPUI's test scheduler rejects wakeups from other threads (the PTY reader
/// thread), so tests poll on the scheduler's own clock instead.
#[cfg(test)]
async fn next_bytes(
    rx: &flume::Receiver<Vec<u8>>,
    cx: &mut AsyncApp,
) -> Result<Vec<u8>, flume::RecvError> {
    loop {
        match rx.try_recv() {
            Ok(bytes) => return Ok(bytes),
            Err(flume::TryRecvError::Disconnected) => return Err(flume::RecvError::Disconnected),
            Err(flume::TryRecvError::Empty) => {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(5))
                    .await
            }
        }
    }
}

#[cfg(test)]
mod scrollbar_tests {
    use super::{TermHitLayout, TermScroll};
    use crate::terminal::event::GpuiEventProxy;
    use crate::terminal::state::TerminalState;
    use alacritty_terminal::grid::Dimensions as _;
    use gpui_kit::component::scroll::ScrollbarHandle as _;
    use gpui_kit::{point, px};
    use parking_lot::Mutex;
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    /// 10 rows, 100 lines of output → scrollback above the screen.
    fn handle() -> TermScroll {
        let (tx, _rx) = channel();
        let mut state = TerminalState::new(80, 10, GpuiEventProxy::new(tx));
        for i in 0..100 {
            state.process_bytes(format!("line {i}\r\n").as_bytes());
        }
        let layout = TermHitLayout {
            origin: point(px(0.), px(0.)),
            cell_width: px(8.),
            cell_height: px(10.),
            cols: 80,
            rows: 10,
        };
        TermScroll {
            term: state.term_arc(),
            layout: Arc::new(Mutex::new(Some(layout))),
        }
    }

    #[test]
    fn thumb_follows_display_offset_and_drag_scrolls_back() {
        let h = handle();
        let history = h.term.lock().grid().history_size();
        assert!(history > 50, "history {history}");
        // Live bottom: offset = whole history scrolled past.
        assert_eq!(f32::from(h.offset().y), -(history as f32) * 10.0);
        assert_eq!(
            f32::from(h.content_size().height),
            (history as f32 + 10.0) * 10.0
        );

        // Drag the thumb to the very top.
        h.set_offset(point(px(0.), px(0.)));
        assert_eq!(h.term.lock().grid().display_offset(), history);
        assert_eq!(f32::from(h.offset().y), 0.0);

        // And back to 20 lines above the bottom.
        h.set_offset(point(px(0.), px(-((history - 20) as f32) * 10.0)));
        assert_eq!(h.term.lock().grid().display_offset(), 20);
    }
}
