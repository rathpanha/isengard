# Current status

Shipping editor (v0.3.42): welcome, multi-root workspaces, file tree, tabs,
tree-sitter editor, LSP Install, Bun + `bun fmt`, terminal, search, Source
Control, Claude Agent panel (ACP), and in-app updates on Linux /
macOS / Windows. Early phased plan (egui → Kit → Agent v1) is finished — do
not treat “Phase 5” as open work. Gaps and deferred items are only under
**Known issues** and **Roadmap** below.

What works today:

- **Welcome:** Start is two columns (workspace | folder/file) with a vertical
  rule; New File (`⌘N` / `Ctrl+N`) opens an untitled buffer (save dialog only
  on Save / dirty close). Recent workspaces then recent folders (max 8 each,
  × to remove; empty lists hidden). Details in [design.md](design.md).
- **Workspaces:** multi-root folders in one window; `.isengard-workspace` JSON
  (relative folder paths); Add Folder / Open / Save As / Close Folder or
  Close Workspace (label tracks single-folder vs named/multi-root); root
  context menu remove; switching or quitting closes tabs (unsaved +
  untitled-workspace prompts). Workspace file `settings` overlays
  `editor.fontSize` / `font_size`, `editor.tabSize` / `tabSize`,
  `editor.formatOnSave` (does not rewrite user `config.json`). File
  **Save As…** (`⌘⇧S` / `Ctrl+Shift+S`) writes a copy and rebinds the tab
  (original file untouched). Session restore (tabs with cursor/scroll +
  expanded tree dirs) per folder/workspace in `config.json` `sessions`
  (tabs + dirty/untitled text, sidebar strip, search query, git
  drafts/selection; terminal layout/cwds only — clean shells; cold start
  still welcome) — see design for restore rules. Save cancelled
  mid-close/quit toasts instead of failing silently.
- **File tree:** Kit `Tree` while a workspace is open; lazy load; dirs first,
  case-insensitive; hides `.git` / `.DS_Store`; full Material Icon Theme;
  gitignored rows shown muted; dirty git paths tint the label (modified/
  rename → warning, new/untracked → success, deleted/conflict → danger;
  parent folders roll up); indent guides (design owns the pixel rules);
  sticky folders (open ancestors of the top row pin under it, VS Code style;
  click a pin to jump to the folder; off while an inline name input is open).
  **Compact folders:** single-folder chains share one row (`src/main`,
  `co.istad.rathpanha.ecommerce.gateway` under a `java` source root) — see design.
  **Java project structure:** folders get Material icons by role — module
  (a `pom.xml` / `build.gradle*` folder), `src/main/java` (source), `src/test/java`
  (test), `resources`, and package folders below a source root; a module's
  `target/` / `build/` is dimmed. In a source root or a module, a folder's menu
  has **New ▸** (File, Folder, Java Class, Interface, Enum, Record, Annotation,
  Abstract Class, Exception, Package, in a test root JUnit Test, in a Spring
  Boot project Spring REST Controller / Service / Repository / Configuration /
  JPA Entity, on a build folder Maven / Gradle Module… and, for a Spring Boot
  Maven parent, Spring Boot Module…), each row with the tree's full-colour icon
  (`ui/file_tree.rs::icon_item` over the vendored `menu_element_labelled`).
  Generated code (types, module poms / build files) is written with the
  project's tab size, 2 spaces unless the footer says otherwise
  (`java_project::reindent`; an existing parent pom keeps its own indent).
  Names are typed inline; `sub.Name` creates
  the sub-package; the `package` line comes from the folder, invalid Java names
  are refused. **Package** takes `a.b.c`. A new **Maven module** writes the child
  `pom.xml`, adds `<module>` (and `<packaging>pom`) to the parent pom and creates
  `src/main/java` / `resources` / `src/test/java`; **Gradle** adds `include` to
  `settings.gradle(.kts)` plus a `build.gradle(.kts)`; both then reload the
  project. `.java` rows: **Run** (when it has `main`, same as the Services play),
  **Copy Qualified Name**, **Copy Path from Source Root**; `pom.xml` /
  `build.gradle` rows: **Reload Project**, **Add as Maven Module** (folder not
  listed in its parent pom). **Move / rename refactor:** after a tree rename,
  move or drag of a `.java` file or package folder, the moved files' `package`
  line, the renamed type's own name, `import`s and fully qualified / same-package
  uses elsewhere in the workspace are rewritten on disk (text-based, whole words;
  imports added for old-package siblings the moved file used; a toast says how
  many files changed). It is not semantic: wildcard imports, same-name types in
  other packages and string / reflection uses are not handled — use the language
  server's rename for in-editor symbol renames. There is no New Java Project
  wizard (removed until it is fully supported). Not done: Spring Boot Gradle
  module, module-info.java, marking arbitrary folders as source roots, Kotlin
  templates, Spring / Kotlin starters, creating a whole new project.
  Context menu: files Cut / Copy / Paste / Reveal in File Manager (Finder / File Explorer) / Rename /
  Delete; folders New File / New Folder / Cut / Copy / Paste / Reveal / Rename / Delete (multi-root roots also Remove Folder from Workspace; roots can't be cut).
  **Multi-select:** Ctrl/Cmd+click toggles rows (the previously selected row
  joins on the first click; no open / expand while Ctrl is held; a plain click
  clears it; workspace roots can't be marked). Cut / Copy / Paste, Delete
  (one Trash toast) and drag-to-move act on every marked row (nested picks fold
  into their folder). No Shift range-select yet.
  **Cut / Copy / Paste** (menu or `⌘X`/`⌘C`/`⌘V` with the Tree focused; one
  in-app clipboard, not the OS one): paste into the folder row, a file row's
  parent, or the root (no selection / blank-space menu). Cut + paste = move
  (open tabs follow, clipboard then empties; same-folder paste is a no-op);
  the source row shows a Scissors (dimmed) / Copy icon; copy keeps the clipboard, deep-copies folders, and never overwrites — a taken
  name becomes `a copy.txt`, `a copy 2.txt`. A folder can't go into itself.
  Right-click empty space in the tree panel → New File / New Folder at
  the workspace root (sole root when single-root; first root when multi).
  Mini toolbar above the tree: New File / New Folder (selection's dir,
  else root) so create still works when the tree has no blank space.
  Rename / New File / New Folder are inline in the tree (Enter/blur
  commit, Escape cancel). Drag a row onto a folder (a file row → its
  folder; blank space → first root) to move it; open tabs follow;
  self/descendant and same-folder drops are refused. Multi-root: drag a root
  row onto another root (insert before) or blank space (last) to reorder —
  the first root is the agent's primary folder, so it reconnects (chat
  resumes) and the order is saved to the `.isengard-workspace` file. Rows
  inside a folder stay sorted (dirs first, A–Z); no manual order. Clicking a tree row focuses the Tree (preview
  open does not steal focus); `F2` rename; `Delete` / `Backspace` → OS
  Trash. Double-click focuses the editor.
- **Tabs:** Kit `Tab`s in `h_flex` (not `TabBar` — needed for per-tab
  `ContextMenu`); Material file icon + name as tab children; Close / Close
  Others / Close All; preview tabs; dirty mark (cleared by undoing back to
  the saved text); Markdown/SVG Edit–Preview;
  raster image preview tabs; drag within the strip to reorder (persists in
  session). Details in design.
- **Editor:** Kit `Editor` + tree-sitter for every language Kit vendors via
  `tree-sitter-languages` (GraphQL/TSX highlight queries patched — Kit ships
  empty/delta queries); line numbers, indent guides, search; unknown
  extensions stay Plain Text. Syntax: Ayu Darker; editor/gutter bg = sidebar.
  Markdown/agent code blocks: same tokens on muted gray (`theme::text_view_style`).
  **IntelliSense (LSP):** not bundled into the app binary. **Install** downloads
  into `dirs::data_dir()/isengard/lsp/` (bin + pkg) — never `npm -g` / brew /
  pip / rustup into the user toolchain. Resolve: app-local first, then system
  `PATH`. Recipes: native release assets (rust-analyzer, taplo, marksman, zls,
  lua-language-server), `GOBIN=…/lsp/bin go install` (gopls), and
  `bun add` run inside `…/lsp/pkg/…` for npm-packaged servers, which then run as
  `bun <script>` (Node is no longer used; the Bun package cache stays under
  `…/isengard/runtime/bun-cache`). Existing npm-era installs keep working until
  Remove + Install; they run on Bun too once it is present. Only the agent
  adapter is verified on Bun so far — the language servers are untested.
  `pylsp` / `clangd` / etc. stay PATH-only (no Install). Also detected (HTML /
  CSS / plain-text highlighting where Kit has no grammar): Angular
  (`*.component.html`, `ngserver` Install), SCSS / Less (CSS server), Prisma,
  Elm, PureScript, Solidity, Perl, PHP (Install); PATH-only servers for XML,
  Dart, Haskell, OCaml, R, Clojure, Erlang, Nim, Terraform, Nix, Gleam,
  Objective-C, LaTeX, Typst, F#; highlight-only for Julia, PowerShell, Groovy,
  INI, Pug, Handlebars, CoffeeScript. All untested against real servers. Vue (`.vue`, HTML
  highlighting) uses `vue-language-server`; TS-in-`<script>` forwarding to
  tsserver is not wired, so script features are limited (untested).
  **Bun** (pinned 1.5.0, `lsp/bin/bun`): first launch without it (not app-local,
  not on `PATH`, not `~/.bun/bin`) shows a non-dismissable **Set up Bun** dialog
  (Install / Quit). Windows `.cmd` shims are not moved to Bun yet.
  Status bar: one LSP icon → short list with Install / Remove (Remove deletes
  app-local files only; ready/PATH probes are cached — never re-run every
  paint). Go-to-definition defers cross-file opens (avoids GPUI nested-update
  panic). **Code Actions / quick fixes:** shown as a normal context menu (`src/app/quick_fix.rs`), not Kit's popup: `Alt+Enter` or the red lightbulb (over the line number of a line with a reported problem) opens it at the cursor, and the right-click menu gets the same entries on such a line (fetched ahead and the cursor line read at render time: the editor builds its context menu inside its own state update, and reading that state there panicked — "cannot read InputBaseState while it is already being updated" on every editor right-click, fixed; test `right_clicking_the_editor_does_not_panic`). Grouped quick fix / refactor / source with icons, ending in "Add to agent context". The request carries the server's diagnostics for the cursor line (`lsp/bridge.rs` keeps the raw `publishDiagnostics`) — without them jdtls offers no quick fixes. Kit's popup is still on `Ctrl+.` / `⌘.`. Our own fix on top of jdtls: "Add public no-args constructor to <Super>" for the "Implicit super constructor X() is undefined" problem (`lsp/super_ctor.rs`; edit computed from go-to-definition on the `extends` name, so only for source classes, not jars). jdtls hands out actions as handles into one request and any `didChange` (hover / completion send one) voids them, so a resolve that comes back empty repeats the request and resolves the fresh action. Gaps: jdtls words its fixes its own way (`Add constructor 'X(int)'`), no Unimplement or Seal class; the bulb shows on any problem line (a fix may not exist); no preview pane. Format Document
  (`⇧⌘I` / `Ctrl+Shift+I`; format-on-save default on via `lsp.format_on_save`;
  sends the tab's indent, footer shows `Spaces: N` / `Tab Size: N`).
  **Tab size per project:** clicking that footer item opens a 2 / 4 / 8 popover;
  the pick is saved in `config.json` as `project_tab_sizes[<root folder>]`, wins
  over `tab_size` and over the size detected from a file (hard tabs are still
  detected), re-sizes that project's open tabs and drives new Java code; existing
  text is not reindented (`app/files.rs::tab_size_for` / `set_project_tab_size`).
  **`bun fmt`** formats js/ts/jsx/tsx/json/css/html/yaml/md first (Prettier-
  compatible; project `.prettierrc` / `.editorconfig` win, else the configured
  `tab_size`); other files use the language server. No formatter → plain save,
  `bun fmt` error → warning + plain save. Runs synchronously (no timeout yet),
  Rename Symbol (F2 in editor, dialog), `textDocument/didSave` after write.
  Saving `config.json` with `lsp` changes restarts servers and re-attaches
  open tabs. `config.json` → `lsp`. Untitled buffers skip
  LSP until saved. Command-only code actions run via
  `workspace/executeCommand` (and `workspace/applyEdit` when the server
  pushes edits).
- **Java / JDK:** **verified on Linux only — macOS and Windows are untested** (JDK scan paths, `mvn` / `gradle` launch, stopping services, jdtls launcher). **Stopping a service:** Stop notes every process under the tab's shell (`PtySession` pid + `Sampler::descendants_of`, plus the RAM sampler's 2 s samples; build daemons such as the Gradle daemon are left out), then sends Ctrl+C. On Windows Ctrl+C makes `cmd.exe` ask "Terminate batch job (Y/N)?" for each running `.cmd`; the reader task answers each prompt as it appears. The tab counts as ended only when the shell has exited **and** none of those processes is alive (`TerminalPanel::watch_task_exit`, polled every 300 ms on every platform — pty EOF is no signal: ConPTY never reaches it, and on Unix an orphan that closed its terminal does not hold it), so a Restart never starts next to a JVM still holding the port. After 10 s (`STOP_GRACE`) what is left is killed per pid (`pty::kill_pids`: SIGTERM then SIGKILL; Windows `taskkill /PID /T /F` for each pid, since `/T` from an exited `cmd` finds nothing) and the tab closes, with a warning naming any process that would not die. Closing a tab or quitting kills the remembered tree too. Not covered: an app started by a build daemon (`gradle bootRun` runs it under the Gradle daemon, outside the shell's tree). Written without a Windows machine. Isengard never installs a JDK. It scans `JAVA_HOME`, the
  first `java` on `PATH`, and the usual install folders
  (`/usr/lib/jvm`, `~/.sdkman`, `~/.jdks`, macOS `JavaVirtualMachines`,
  Windows `Program Files\Java` / Adoptium / Microsoft / Zulu / Corretto) by
  reading each home's `release` file (needs `bin/javac`, so a JRE is skipped).
  The scan runs on the first Java context (a `.java` tab, or a root with
  `pom.xml` / `build.gradle*` / `settings.gradle*`) and is cached; **Re-scan**
  refreshes. Status bar `JDK 21` item (Java contexts only) → popover listing
  JDKs (check = active), **Add JDK…** (folder picker, saved in `config.json`
  `java.homes`) and **Re-scan**. The choice is stored per workspace
  (`sessions.*.java_home`); default is the saved JDK, else `JAVA_HOME`, else
  the newest. No JDK found → one **No JDK found** dialog per run (Download JDK
  → adoptium.net / Add JDK… / Re-scan).
  **jdtls (Java IntelliSense):** status-bar LSP list **Install** downloads the
  pinned Eclipse JDT LS 1.57.0 (the newest milestone that runs on JDK 21; 1.63
  needs JDK 25) into `…/lsp/pkg/jdtls` with an Isengard launcher in `lsp/bin`.
  Two JDKs: the **server JDK** (newest installed 21+, automatic) runs jdtls;
  the **project JDK** (your pick) is jdtls' default runtime and every other
  installed JDK is offered as a runtime, so Java 8/11/17 projects work. Only
  older JDKs installed → one warning toast, jdtls is not started. Heap cap
  `-Xmx1g` (`config.json` `java.jdtls_xmx`, e.g. `"512m"`); the per-workspace
  index lives in `<cache dir>/isengard/jdtls-data/<hash>`. Picking another JDK
  restarts the language servers. A `jdtls` on `PATH` is used if there is no
  app-local one (gets `JAVA_HOME` + `-data`). Verified on Linux with JDK 21
  (initialize round-trip via the ignored `jdtls_recipe_installs_a_launchable_server`
  test); see **Verified / untested** at the end of this Java block.
  **Measured baseline** (ignored test
  `lsp/baseline.rs`: `cargo test -- --ignored --nocapture jdtls_baseline`, runs
  our exact launch on a /tmp copy of a real project — Spring Boot 4.1.1 / Java
  21, 34 Maven modules, Lombok + MapStruct): jdtls (on JDK 25) imports it in
  ~7 s, RSS ~1.2 GB / peak ~1.4 GB at `-Xmx1g`, writes **no** Eclipse metadata
  into the project, reports progress only through `language/status`
  (`Starting` with a % message → `ProjectStatus` → `Started` → `ServiceReady`;
  no `$/progress`, which needs the client capability). **Lombok:** when any
  `pom.xml` / `build.gradle*` under the folders mentions `lombok` (bounded
  walk, skips `target` / `build`), jdtls starts with a `-javaagent` for it —
  without that, `@RequiredArgsConstructor` etc. gave false "blank final field
  may not have been initialized" errors (4 of 10 sampled files; now 0 of 14).
  The jar is Isengard's own pinned `lombok.jar` (1.18.48, fetched by the jdtls
  **Install** into `…/lsp/pkg/jdtls/`), else the newest `lombok-*.jar` in
  `~/.m2`; with neither, a **Download Lombok?** dialog (once per run) fetches
  the pinned jar from Maven Central, then restarts the language servers.
  Adding Lombok to a build file restarts them too. The installed `jdtls`
  launcher script is rewritten at launch when this build's differs. MapStruct
  interfaces show no errors.
  **Import progress:** jdtls's `language/status` reports (`Starting` with a
  `24% … Importing project common` message, `ProjectStatus`, `Started`,
  `ServiceReady`, `Error`) feed a status-bar item shown in Java contexts: a
  Kit `Spinner` + `Java · 24% Importing project common` (cut at 44 chars)
  while starting, a danger `CircleAlert` + `Java · <message>` on error,
  nothing once ready (the LSP icon's green dot says that). A "starting" report
  not refreshed for 60 s stops counting as busy (a quiet server never spins
  forever). The LSP popover row of a starting server carries the same text.
  Measured on the real project: 19 distinct states over ~7 s, ending Ready.
  **Reload on build changes:** the file watcher batch is forwarded to jdtls as
  `workspace/didChangeWatchedFiles` for `.java`, `pom.xml`, `build.gradle*`,
  `settings.gradle*`, `gradle.properties`, `lombok.config` (created / changed /
  deleted, 500 per message) — jdtls only knows what the editor sends, so a pom
  changed by `git pull` or a generator used to go unnoticed. jdtls runs with
  `java.configuration.updateBuildConfiguration = automatic` (its default,
  "interactive", asks via a `language/actionableNotification` we do not show).
  The same batch refreshes the Java view (Services / Maven / Gradle) and the Lombok
  check. **Reload project** (toolbar of the Maven / Gradle sections) re-reads
  the build files and sends `java.project.import`; progress shows in the status
  bar; without a running jdtls it only re-reads and warns. Verified on the real
  project (`jdtls_baseline`): adding a dependency to a module pom is in that
  module's classpath after the watch notification, and removing it is gone
  after `java.project.import` (classpath via `java.project.getClasspaths`,
  whose options argument must be a JSON **string**).
  **Recovery:** a language server whose process ends on its own (crash, OOM
  kill) is noticed — the event thread reports the exit with the client's
  identity, so a late report never blames its replacement — marked failed
  (LSP icon red, popover row red) and, for jdtls in a Java context, the
  status-bar item becomes a danger **`Java · Language server stopped —
  Restart`** button. Every running or failed server row in the LSP popover has
  a **Restart** (`RotateCw`) button; Restart re-attaches the open tabs (it
  restarts all servers). Opening another Java file after a crash also starts a
  fresh server. **Clean index…** (Maven / Gradle section, next to Reload project)
  asks first, then stops jdtls, deletes its per-workspace index
  (`<cache dir>/isengard/jdtls-data/<hash>`, off the UI thread) and restarts —
  nothing in the project changes; the next import is a full one. Still manual:
  if jdtls keeps dying on a big project, raise `java.jdtls_xmx`.
  **Service run options:** a gear button on each Services row opens VM options (a wrapping text area) /
  Program arguments / Active profiles (per service, `sessions.*.java_service_options`,
  applied on the next start). Spring Boot on Maven: `-Dspring-boot.run.jvmArguments`,
  `…arguments`, `…profiles`; Gradle `bootRun`: `--args` (profiles as
  `--spring.profiles.active`, **no VM options** — `bootRun` has no switch); plain
  mains: program args only (`-Dexec.args`). No working dir yet. The `+`
  next to a build name is different: a saved raw Maven/Gradle command for the folder.
  **Environment variables:** the same dialog has an editable table (enable
  checkbox, name, value, lock = secret, delete; Add, Import file…, Paste…,
  Load Nacos template = four `NACOS_*` placeholder values (`your-…`, `*.example.invalid`) that replace the list in the dialog until Save; they are not working configuration) plus the **Effective environment**, shown live under the table
  (merged preview, secrets masked, each row tagged `global` / `service` / `inherited from Isengard's environment`; names the service's `bootstrap*.yml` needs that only the process environment has are listed dimmed, names nothing has as `not set`) and **Global variables…** (also a button in the Services menu).
  Order: inherited env → global (`config.json` `java.env`) → per-service
  (`sessions.*.java_service_options.*.env`), later wins; names are case-
  insensitive on Windows only. Names `^[A-Za-z_][A-Za-z0-9_]*$`, no repeats in a
  list (Save refused, error shown live); `.env` import skips blanks / `#`,
  accepts `export `, `'…'` / `"…"` values (`\n \" \\`), ` #` trailing comments.
  A launch passes the pairs through the spawn's env, never in the command
  line; because the task runs in a login shell whose rc files often export
  the same names, the line starts with `export NAME="$ISENGARD_ENV_NAME"`
  (names only). A **disabled** entry is simply not provided — a name your
  shell profile exports still reaches the service. Before a start, `src/main/
  resources/bootstrap*.yml|yaml` of the module is scanned (regex, no YAML) for
  `${NAME}` without `:default` that is neither in the effective env nor in
  Isengard's own environment → a warning toast naming variable and file (a second one when a name comes only from Isengard's own environment, not the service config); the
  start goes ahead (a shell profile may still provide it). A running service
  whose effective env changed since it started gets a warning button
  (restart required) in the Services section. Secrets are stored **in plain
  text** in `config.json` (written 0600 on Linux / macOS; Windows relies on the
  profile ACL), masked in the UI (Kit mask toggle reveals), and masked in
  `Debug` output. Not done: Windows / macOS untested; Phase 2 "local
  overrides" panel (Nacos failover files) — `EnvEditor` / `EnvVar` are
  list-generic so a second list can reuse them.
  **Maven settings…** (button in the Maven section header): a dialog with the two options
  IntelliJ has, **User settings file** (`mvn -s`) and **Local repository**
  (`-Dmaven.repo.local`), per workspace in `sessions.*.java_maven_settings` /
  `java_maven_repo` (blank = Maven's default; `~/` expands; a settings file that
  does not exist is refused). Every Maven task and run configuration gets them
  on its command line (also with the wrapper); Gradle ignores them. jdtls gets
  the settings file as `java.configuration.maven.userSettings` and the repo as
  `-Dmaven.repo.local` via `JAVA_TOOL_OPTIONS`; a change restarts the language
  servers when a Java tab is open. Unit + UI tested; **not yet checked against
  a real jdtls** that it resolves dependencies from the custom repo.
  **Java view (sidebar):** one panel in the left sidebar holds **Services**
  and, below it, a **Maven** and / or **Gradle** section; each section folds
  and the panel scrolls as one. Its strip button (`Coffee`, after SSH) shows
  only when there is something Java to list; a green dot marks running tasks and
  the last import's check / cross sits on the icon. It stays open while you
  work (nothing closes on run or reload) and is remembered per workspace; a
  saved Java view in a folder with nothing Java shows Explorer. With the sidebar
  hidden, the running dot and sync mark are hidden with it.
  **Maven / Gradle sections:** a root with `pom.xml` or `build.gradle*` /
  `settings.gradle*` (Maven wins if both) adds a section for that tool, listing, per build folder, Maven: clean, compile, test, package, clean install (+
  `spring-boot:run` when the pom mentions spring-boot); Gradle: clean, build,
  test (+ `bootRun` for the Spring Boot plugin, else `run` for `application`).
  Multi-root shows one group per build root. A click opens a new terminal tab
  titled e.g. `mvn clean install` (not restored with the session) that runs
  the project wrapper (`mvnw` / `gradlew`) if present, else `mvn` / `gradle`
  from the user's login shell `PATH` (Unix: `$SHELL -l -i -c`; Windows:
  `cmd /C`, untested). Without a wrapper, a login-shell `command -v` probe
  (5 s cap, then assumed present; run in its own session so several
  interactive probes cannot grab the terminal and SIGTTIN-freeze the editor) runs first; missing tool → error toast
  naming the wrapper command instead of an empty tab. The command line itself
  exports `JAVA_HOME` + `PATH` for the selected project JDK (rc files like
  sdkman cannot override it); no JDK → the No JDK dialog.
  **Services section:** every runnable class in the workspace, with what runs from it,
  (`.java` with `static void main(`; test-source ones sit in a collapsed per-project "Tests (N)" row and are not in Start all, found by a background scan on
  open and when a `.java` / `pom.xml` / `build.gradle` changes; skips `target`,
  `build`, `out`, `dist` outside `src`, `node_modules`, gitignored). Grouped under a
  project-name heading (outermost folder with a build); within a project Spring Boot apps
  (`@SpringBootApplication`) come first, then by name; each row shows only
  the service name (no folder). The play button runs it in the service's own module (nearest
  folder up to the workspace root with a `pom.xml` / Gradle build — so a
  workspace of many microservice folders works): Spring Boot →
  `spring-boot:run -Dspring-boot.run.main-class=<Class>` (Gradle `bootRun`),
  others → `exec:java`, no build → `java File.java`. The tab is titled with the
  class name. The Java button shows for services even without a root build file.
  **Closing a terminal tab** whose program is still running (a service, a
  task, or a foreground job in a shell) asks first (Stop & Close / Keep
  Running) and stops the program with the tab (SIGTERM to the job and the tab's
  shell group, SIGKILL after ~1s, off the UI thread). Quitting asks the same way
  and stops everything the same way. So does leaving the folder / workspace
  (open another folder or workspace, Close Folder / Close Workspace): **Stop
  running programs?** → Stop & Continue / Keep Running; the terminals closed by
  the switch stop their programs the same way (no silent hang-up).
  **Scrolling:** the Java view is one scroll area. The LSP / JDK popover lists
  get a fixed height and a scrollbar once long — a popover is auto-height, so
  `max_h` alone would just grow it.
  **Running instances (accordion):** there is no separate Running list. Each
  service row in the Services section carries what runs from it: a summary
  (`:8080` for a lone instance with a known port, else `N running`), a
  **Restart** button, a stop for all its instances and, at the far right, a
  chevron. The chevron opens an accordion of its instances (status mark, tab
  title — `Name`, `Name (2)`, … — the port the program announced in its
  output (`Tomcat started on port 8080`, Netty / Jetty / Undertow, `Listening
  on: http://host:port` — first match wins; no port until it prints one), a
  restart and a stop for that instance). Folded by default; open / folded
  state is kept while the workspace is open, not persisted. Clicking an instance shows its
  terminal tab.
  Running tasks that are not services (`mvn clean`, run configurations)
  appear under a **Tasks** heading with the same accordion (no restart).
  **Start all** and **Stop all** are two icon buttons in the section header (Stop all only
  while something runs; Start all skips services that already run and services
  whose **Include in Start all** checkbox (the only checkbox on the row;
  kept per folder / workspace in `sessions.*.java_skip_start_all`, default
  ticked) is off). A long list scrolls with the scrollbar clear of the row
  checkboxes (right padding). A program
  that exits on its own leaves the list; its tab stays open with the output.
  There is no separate "Run File" button — start a class from the Services
  list. Quitting terminates running tasks like any terminal program.
  **Loading indicators** (design.md: the control that started the work shows
  the spinner): the **play** button while a start is pending — from the click
  (the `mvn` probe can take a moment) until the program announces it is up
  (port, or `Started X in N seconds` / `started in Ns`) or 45 s have passed
  (a plain `main` prints neither); the **stop** button while a stop is
  pending (Ctrl+C sent, program still alive); the **restart** button while
  the old instance is stopping. Instance rows show a `Spinner` in place of the
  green dot while starting or stopping.
  **Stop closes the terminal:** stopping from the menu (instance, service, or
  Stop all) closes the instance's terminal tab once the program has exited —
  without moving keyboard focus. A program that exits on its own (crash) keeps
  its tab. **Restart** stops the instance(s) the same way and, when each has
  exited, starts the service again as the same kind of instance (a primary
  stays primary, an extra one keeps taking a free port) with the same number
  (`Name (2)` restarts as `Name (2)`). Starting a service twice before its
  first tab exists starts only one (unless multiple instances are allowed).
  Accepting an auto-import completion (Tab / Enter) keeps the caret after the
  inserted name; the import edit above it no longer drags it to the import line
  (`lsp/bridge.rs::accept_completion_with_imports`).
  **Maven reactors:** a service whose module is listed (directly or through
  aggregator poms) in the project's root `pom.xml` starts in two steps from the
  root. First one shared **Build <project>** tab runs
  `mvn -pl .,<m1>,<m2>,!<m1>,!<m2> -am install -DskipTests` for every service
  queued (Start all is one build); when it exits 0 the tab closes and each
  service runs `mvn -pl <module> <run>` in its own tab
  (`app/java.rs::queue_reactor` / `flush_reactor`,
  `java_tasks::Build::reactor_install_command` / `reactor_run_command`). Only one
  build per reactor runs at a time, since parallel ones write the same `target/`
  folders; a start or restart during a build waits for the next one. A failed,
  stopped or closed build tab starts none of its services, and Stop all drops the
  waiting ones. `clean` is added when jdtls error stubs exist. A service module
  is not installed (so its `package` plugins do not run) unless another module
  depends on it. Spring Boot is detected from the module's own pom, not the
  root's. jdtls and a `mvn` run by hand are not held back by this. Not driven in
  the real window.
  **Allow multiple instances** is a checkbox in the service's Run options
  dialog (gear on the row; applied on Save; kept per folder / workspace in
  `sessions.*.java_multi_services`, default off). Off → starting a service that
  already runs only shows its tab and a toast; on → every start adds an
  instance. Instance numbers per service never repeat. A **further Spring Boot
  instance** is started with `--server.port=0` (Maven
  `-Dspring-boot.run.arguments=…`, Gradle `--args=…`) so it takes a free port
  instead of dying on "port already in use" — the first instance keeps its
  configured port, and the chosen port shows in the menu once printed.
  Non-Spring mains get no port change. Run configurations and Maven / Gradle
  tasks are not gated: they always start another run (put a port in the
  arguments yourself).
  **Starting:** only a service's play button starts it (the row is not a click
  target), so several services can be started in a row.
  **Run configurations:** the `+` next to a build's name opens a dialog (name +
  raw Maven/Gradle arguments, e.g. `spring-boot:run
  -Dspring-boot.run.profiles=dev`); saved per workspace in
  `sessions.*.java_runs`, listed under that build with a delete ×, run like any
  task. Same name + folder overwrites. No env / VM-option / working-dir fields
  — put them in the argument string.
  **Plain terminals:** new shell tabs in a Java project start with `JAVA_HOME`
  and `PATH` set to the project JDK (tabs already open keep theirs; a shell rc
  that exports `JAVA_HOME` still wins there — task tabs are immune).
  **Not done: debugging.** It needs a DAP client, the `java-debug` jdtls
  plugin, breakpoints in the editor gutter and a debug panel; Kit's `Editor`
  has no gutter-click / breakpoint hook today (would be a vendor patch).
  Also not done: Spring Boot detection beyond the pom / Gradle plugin text,
  Run/Stop icons next to `main` (no code-lens UI in Kit).
  **Library sources (Go to Definition on JDK / Spring / Lombok types):** jdtls
  answers nothing for a binary type unless the client says
  `extendedClientCapabilities.classFileContentsSupport` — we did not, so it
  looked like Go to Definition did nothing outside your own code. Now it
  returns a `jdt://contents/…` URI; the editor asks `java/classFileContents`
  for the source (the JDK's own, an attached `-sources` jar, or decompiled),
  keeps it as `<cache dir>/isengard/jdt-sources/<jar>/<package>/<Name>.java`
  and opens that **read-only** (the Editor flag is set at paint; the tab is
  never sent to the language server). Verified in the real window with the
  ignored `go_to_definition_with_real_jdtls` UI test (a cross-module import
  and `java.util.List`).
  **Verified / untested (Java).** Verified against the real project — Spring
  Boot 4.1.1, Java 21, 34 Maven modules, Lombok + MapStruct — by the ignored
  tests `lsp/baseline.rs` (import, memory, Lombok / MapStruct diagnostics,
  reload) and `lsp/features.rs` (`cargo test -- --ignored --nocapture
  jdtls_features`, 15 checks, all passing, raw LSP with our client
  capabilities and launch): go-to-definition across modules (to the module's
  source, 0.1 s), hover (first one cold: 3–5 s), find references (46 on a
  domain class), workspace symbols, outline, completion after `x.` (12 of 12
  real calls offered), rename of a Lombok field / a plain field / a local
  variable (each result applied and recompiled clean), diagnostics on a
  syntax error and clearing after the fix (0.6 s each), go to definition of a
  JDK / Lombok type (a `jdt://` source), format document
  (with the file's detected indent: 100 % of lines identical to the original),
  organize imports as a code action. **Rename note:** jdtls returns ONE edit
  spanning the first to the last occurrence (a minimal diff, not one edit per
  occurrence) — `apply_text_edits` handles it (regression test). **Still
  untested:** the Windows `.cmd` launcher and macOS; Gradle projects; Kotlin /
  Groovy sources; a JDK 21-only machine (the runs used JDK 25); annotation
  processors other than MapStruct; the app's own UI bridges (completion
  popup, hover card, rename dialog) against a real jdtls — the ignored tests
  speak raw LSP, the UI tests use no server; multi-root workspaces with Java.
  **Not built yet (IntelliJ gaps):** Problems panel, find-usages panel, go to
  class / symbol, outline view, test runner, run-configuration env / VM
  options, debugger.
- **RAM / CPU readout:** footer item (always on, no setting) with a breakdown
  popover; numbers are resident memory (RSS / Working Set) summed over each
  process subtree, CPU as a share of the whole machine (all cores = 100%, unlike `top`'s per-core scale; first reading is 0).
  Shared pages are counted per process, so totals run slightly high. Running
  Docker containers are listed under **Containers** and counted in the total,
  from `docker stats` every 5 s (every 30 s while the window is not focused; on
  Linux only when the daemon already runs, so the readout never
  socket-activates it). On Linux (glibc) the same sampler hands freed heap back to the OS (`malloc_trim`) while the editor is over 512 MB, at most every 30 s, and 1 s after tabs or the last window close. Closing the window does not stop its language servers if the process stays in the tray (seen once on Linux, not investigated). Sampler
  cost ~21 ms per 2 s on a background thread; every 10 s while the window is
  not focused. With the popover closed the app repaints only when the footer
  text (the two totals) changes; terminal tabs repaint only for their own rows. Linux checked against `/proc`;
  Windows / macOS untested.
- **Terminal:** multi-tab bottom panel while a folder/workspace is open (not
  on welcome). Toggle show/hide (`Ctrl+\``); New Terminal (`Ctrl+Shift+\`` /
  header `+`) always adds a tab. Java projects also get a **Terminal |
  Services** header switch that keeps service / Maven / Gradle tabs out of the
  shell list (rules in design.md). The header gear (left) picks the shell new tabs run
  (global `terminal_shell` in `config.json`; empty = `$SHELL` / `ComSpec`;
  interactive tabs only — services keep their own shell; Windows shell
  detection untested). Multi-root asks for root only when creating
  a session, not when restoring a minimized panel. Tab cwds, visibility,
  and height persist per workspace session (fresh shells on restore — no
  scrollback); drag tabs within the strip to reorder. Mouse drag selects
  (double = word, triple = line); copy/paste via OS terminal chords
  (`⌘C`/`⌘V` or `Ctrl+Shift+C`/`V`, chord wins over Toggle Preview when
  focused); Tab / Shift+Tab go to the shell (not focus traversal); URL hover continuous underline + pointer; Ctrl/Cmd+click opens.
  Scroll the wheel / trackpad or Shift+PageUp/PageDown to browse history
  (not restored across restarts). A Kit scrollbar overlays the right edge
  (drag to browse history); `config.json` `terminal_scrollbar: false` hides it
  (read when a tab opens, so it applies to tabs opened afterwards).
- **Sidebar:** hide/show without closing the workspace (View > Toggle
  Sidebar / `⌘B` / `Ctrl+B` / status-bar icon); width + visibility persist
  per workspace session. Explorer ↔ Search ↔ Source Control ↔ SSH via top strip
  (`⌘⇧F` / Find in Files for Search; View > Source Control for Git).
- **Docker (sidebar):** strip button (`Container`) opens every container of the
  machine, grouped by Compose project (the rest under **Other**), with state dot,
  image and status. Start / Stop per row; **Start all** / **Stop all** in the
  header act on every container, without confirmation. Re-read every 3 s while
  the view is visible and the window is active. Uses the `docker` CLI (on Linux
  always `--context default`, the native Engine). No logs, exec, remove,
  images, volumes or compose up/down; rootless Docker's own context is not used
  on Linux.
- **SSH Hosts (sidebar):** lists the aliases in `~/.ssh/config` (`Host` lines,
  `Include` followed, wildcard / `!` patterns skipped; `user@host:port`
  subtitle). Click a row → opens the file holding it (`~/.ssh/config` or an
  included file) with that `Host` block selected, to read / edit and Save like
  any file; the row's terminal button runs `ssh <alias>` in a new terminal tab
  (`ssh` does keys and prompts; tab not restored with the session). The
  settings button next to it ("Connect with arguments…") asks for one-off
  `ssh` options (e.g. `-L 3308:localhost:3308`, split on whitespace, no
  quoting), runs `ssh <options> <alias>` and remembers them per alias in
  `AppConfig.ssh_args` to pre-fill next time; `~/.ssh/config` is never changed
  and the plain button never uses them. Refresh button re-reads the file. No form editor / add / delete yet.
- **Project search:** parallel `ignore` walk + `regex` / `aho-corasick`
  prefilter; cancels in-flight scans on new query; skips `node_modules`/
  `target`/media/binaries and files >1 MiB; open buffers preferred over disk;
  Replace in File / Replace All (confirm); click match to open (result row +
  editor highlight).   Results list paints at most 500 hits. Selecting text in
  an editor soft-highlights other exact occurrences in that file
  (debounced; skipped for buffers >512 KiB).
- **Source Control:** CLI `git`; stacked multi-root repos (flush sections,
  border only between repos); checkboxes for commit selection (select-all
  + per-file; every change starts ticked, a file you untick stays unticked across
  refreshes, new files arrive ticked); commit box height auto 1→6 rows + drag floor to 20; Suggest
  is one `PencilSparkles` menu (Generate heuristic / Claude;
  AI throwaway session, no heuristic fallback on AI failure; scrub drops
  Co-Authored-By / Generated-with / Claude-Session trailers) / Commit from
  selection;
  Open File + discard;
  Pull(N)/Push(N) (Push becomes "Publish Branch" for a branch with no upstream; runs `push -u origin HEAD`) (push/pull/fetch/clone use the interactive shell's `SSH_AUTH_SOCK` on
  unix, so SSH agents set in `~/.bashrc` work from a desktop launch);
  side-by-side diff preview (an added / untracked or deleted file opens just
  the one pane, "New File" / "Deleted", since the other side is empty;
  scroll locked; active row
  highlighted in the change list; restored across sessions while still
  dirty); refreshes when the agent touches the worktree **or** a turn
  ends, and when `.git` repo state changes (HEAD, index, refs, merge / rebase
  markers — commits, pulls, rebases from a terminal); no manual Refresh). Merge/rebase/cherry-pick surfaced as a status line + `U` rows
  first (red while conflicts remain, yellow when cleared); conflict opens
  Current | Incoming tab (locked scroll; Accept chip on each hunk +
  whole-file Accept); Commit refuses leftover markers
  (rebase/cherry-pick → terminal). No persistent staging, branch UI, or
  Accept Both.
- **File watching:** every workspace root is watched (macOS/Windows: one
  recursive watch per root; Linux: per-dir walk off the UI thread so Open
  Folder does not beachball). Edits made outside Isengard (agent shell tools,
  `git checkout`, formatters, other editors) — debounced 300 ms — reload
  **clean** open tabs, refresh loaded tree directories on create/remove/rename
  (expand state kept), and refresh Source Control. A tab with unsaved edits is
  never overwritten: one warning toast per divergence, and Save still writes
  the buffer. `.git` is otherwise ignored; only repo-state paths are reported
  (`watch::is_git_state`), and every git call uses `--no-optional-locks` so
  a status read cannot rewrite `.git/index` and re-trigger the watcher.
- **Save / close:** Save, Save All, close-tab and quit confirmations when
  unsaved (New File is buffer-only until Save; save dialog uses active tree
  dir / root) or while an agent turn or a terminal foreground process (Unix) or a Run-menu
  service / task is running (Quit Anyway / Keep Working). Quitting terminates each terminal's foreground
  program (SIGTERM, then SIGKILL after ~1s) and hangs up the shell, so dev servers
  don't keep their port.
  Linux in-window close × confirms unsaved changes. Save All
  keeps going past a failed file, lists every failure in one toast, and then
  cancels the pending close / quit / switch.
- **Agent panel:** right-hand panel (View > Toggle Agent Panel /
  `⌘⇧B` / `Ctrl+Shift+B` / status-bar `Bot`) chatting with an external agent.
  over the Agent Client Protocol, like Zed's external agents. A command the agent
  runs that fails (live `Execute` tool call → `Failed`, not replayed history) plays
  `command-failed.wav` at once, focused or not (Agent settings popover switch
  "Play a sound when a command fails", `agent.failure_sound`, default on; the
  Terminal settings dialog has the same switch for shell and task tabs,
  `terminal_failure_sound`, default on; both apply live). A finished or failed
  run raises an OS notification + sound when the app is in the background
  (Linux: posted over D-Bus; clicking raises the window with the daemon's activation token)
  (`src/notify.rs`; Mixkit pop sound, logo icon; Linux `notify-send`+`paplay`; macOS
  native `UNUserNotificationCenter` from the app bundle — app icon, listed under
  Isengard in System Settings > Notifications, asks permission on first use — with
  `osascript` only for unbundled `cargo run` builds, plus `afplay`; Windows: PowerShell
  toast under PowerShell's app id + `SoundPlayer` chime, click does not raise — untested).
  Claude is the only built-in agent (the Cursor Agent integration was
  removed; a saved `cursor-agent` workspace slot opens Claude). The panel
  opens straight to Claude, with **Install** when the adapter is missing; a
  custom `agent.command` (tests / non-built-in) replaces it. Claude uses
  Claude Agent (`@agentclientprotocol/claude-agent-acp`, pinned 0.94.0):
  **Install** runs `bun add` inside `…/isengard/agents/claude` (never global; no `--cwd`, and a cache path with a space moves into the folder — a Windows user name like `ASUS 15` once got "installed" into an empty tree; if the entry script is still missing it retries once with `--backend=copyfile`, then reports bun's own output, version and the folder listing; not verified on Windows — only on Linux with a space in the path) and
  the adapter launches as `bun <script>`, else `claude-agent-acp` on `PATH`. Uses the user's
  Claude Code login — no API key in Isengard. Not signed in → login buttons
  run the agent's own `--cli auth login …` in a terminal tab; when that
  program exits the panel reconnects by itself (Retry stays as a fallback).
  Custom agent via `config.json` `agent.command` / `args` / `env`. Streams
  markdown replies + thoughts, tool-call rows (kind icon, path, status;
  2+ consecutive tools — thoughts between them included — collapse into one
  card, see design.md),
  nested subagent rows (Explore/Agent progress while the main turn waits —
  ACP `clientCapabilities.subagents`; Agent settings **Subagent model**
  sets Claude’s `CLAUDE_CODE_SUBAGENT_MODEL`),
  end-of-turn **N Files** change summary as a full-width strip on top of
  the composer (above the chat input; latest turn; collapsed by default;
  `+/-` from git worktree delta since turn start — covers shell
  create/edit/delete — plus Write/Edit/Delete tool paths; expand then
  row-click to open; Git discard removes those paths; strip state persists
  in the workspace session and is spliced back after `session/load` /
  editor restart), plan checklist, inline
  permission buttons (a Claude plan approval also opens the plan as a
  rendered Markdown tab, saved to `<cache dir>/isengard/plans/`), Stop (`.danger()`,
  `session/cancel`), New Chat.
  While a turn runs, Spinner + activity (tool title, or Thinking/Writing/…)
  appear at the bottom of the transcript only (header stays the session
  title; status square still turns warning). Long chats keep ~half-pane
  scroll room under the latest
  message so the end is not glued to the composer.   Composer: type `@` for a
  slim file/folder picker (filter; click/Enter
  inserts an inline token in the prompt Textarea — Material folder/file
  icon + basename, or image thumb; send resolves to ACP blocks in typed order (mid-sentence stays mid-sentence; chips lead); →/Tab
  dives; empty `@` / filters see workspace roots + nested folders via a
  plain FS walk); type `/` for agent slash commands from ACP
  `available_commands_update` (filter; Enter inserts `/name`). Chip row is
  Attach / paste / drag-drop (tree row, editor
  tab, or OS explorer onto the prompt) / `⌘L`·`Ctrl+L` / editor or terminal
  right-click Add Selection to Agent (editor selection or whole file;
  terminal selection → `Terminal` chip) only — bottom-aligned;
  raster paths and pastes show thumbnails; Paperclip opens the OS
  multi-file picker. Mention tokens and paperclip chips also show as
  icon/name or thumbs in the user bubble (tokens at their typed spot, chips after).
  Composer is shown while history loads / session opens (Send disabled
  until Ready) to avoid layout jump. Files embed when allowed; folders are
  resource links;
  images go as ACP `image` when the agent allows (ICO/BMP/TIFF re-encoded to
  PNG for Claude). Agent file reads use the open buffer
  (unsaved text) before disk; writes go to disk and reload the open tab as
  saved. Visibility + width persist per workspace. Shell tools run inside
  Claude Agent (not Isengard's Terminal panel) — ACP client `terminal/*` is
  unused by the pinned adapter, so we do not implement it.
  **Multi-root:** the agent runs in the first root and gets the other roots
  as ACP `additionalDirectories` (new/load/resume; skipped if the agent does
  not advertise it). Adding/removing a folder reconnects the live agent
  (after a running turn) and resumes the chat with the new roots.
  **Chats per folder/workspace:** each folder/workspace has its own panel and
  chat index (`sessions.<key>.agent_chats` / `agent_active`; only chats
  started in Isengard — not `claude` CLI chats). Header chat list
  (`MessagesSquare`): title (first-prompt placeholder, then silent AI title
  on a throwaway session after the first turn; Claude sends no
  `session_info_update`) + relative time, click to open, pencil rename
  (manual or AI Generate for any chat — live, cached, or load-then-generate),
  delete with confirm. Header: session title + context used/size
  (`— / {window}` on open / switch until ACP `usage_update`, then live fill)
  + ghost `Plus` New Chat (`⌘N` / `Ctrl+N` while the Agent composer is
  focused; elsewhere still New File).
  Under the header, Claude plan usage accordion (chevron + 5h/Week; expand
  overlays the transcript for plan name, resets, optional Opus/Sonnet,
  product breakdown) from Anthropic's undocumented OAuth usage endpoint
  using the Claude Code token (macOS Keychain, else
  `~/.claude/.credentials.json`); access tokens are refreshed via
  `platform.claude.com` when expired/401 and written back (refresh tokens
  rotate). Best effort — hidden until the first good fetch (or when a custom
  `agent.command` is set). Polls every 5 min; failures back off (5→60s, or
  1→15 min after HTTP 429). The last good numbers are saved to
  `<cache dir>/isengard/plan-limits.json` (windows that have since reset are
  dropped on load) and shown **dimmed** at startup / while refreshes fail,
  with a "Showing saved numbers" note in the expanded view. No numbers yet
  while rate limited → a one-line "Plan usage unavailable — rate limited,
  retrying" note. A ghost refresh button on the strip (and the note) re-fetches on
  demand. Empty or partial API payloads keep the last good bars.
  Compaction is agent-side (Isengard advertises
  `ClientSessionCapabilities.compaction`); we show Compacting… / a short
  notice — we do not summarize or reset the window ourselves.
  Header ghost `SlidersHorizontal` Agent settings (row: Utility model →
  Model → Version for Improve / titles / Git Suggest → global
  `agent.silent_model`; **Chat model** inherits the open chat). Composer:
  config row (icon+label taps:
  Mode icon tracks Ask/Auto/Plan/ accept-edits — Auto omitted for Claude
  models older than 4.6; Model `Cpu` / Version/Context; one options
  dropdown (Fast Switch + Effort/agent/… choices, stays open across picks)
  on the left so the row fits a narrow panel; OpusPlan Switch pinned right on **Claude**
  when advertised (built-in Claude always advertises it — session `_meta`
  sets flag-tier `model: opusplan`, no terminal `/model opusplan` needed, and
  appends a system-prompt line telling the model the Bash tool already starts
  in the workspace so it should not prefix `cd <workspace>` — the session cwd
  was already correct; this only curbs the habit, it is a nudge;
  off by default — session open pins the concrete Model unless prefs say
  on; Opus in Plan Mode, Sonnet otherwise; Mode change re-pins alias when
  on / concrete Model when off — blocks Claude settings `opusplan` bleed;
  not in Model picker; hides Model/Version/Context while on). Custom
  (non-Claude) agents never show OpusPlan; sticky Claude
  `opusplan` prefs do not hide their composer Model row (Utility already
  lists every advertised model)) sits in a fixed-height band above Attach / Improve
  (`PencilSparkles` silent rewrite on a throwaway session — open chat
  context untouched, chat not marked `turn_running`; Suggest/title leave
  Send alone; Improve swaps to `CircleX` cancel — silent-only, no chat
  Stop; `@` chips + paperclip chips kept; review then Send) / Queue+Stop
  on user turns only (horizontal scroll; disabled until Ready). Picks are remembered per folder/workspace
  (`sessions.<key>.agent_prefs`, seeded from global last-used `agent_prefs`)
  and re-applied to every chat opened — new, loaded, or after a restart.
  Follow-ups while a turn runs go into an outbound FIFO queue (strip
  under the composer with remove; drained when the turn ends).
  (`session/set_config_option`). Process-level agent still comes from
  `config.json` `agent.command` / `agent.silent_model`.
  Switching workspace
  parks the old panel: a
  running turn finishes in the background (approval requests toast), then its
  agent stops. An idle parked panel is dropped at the next workspace switch
  (its transcript was holding memory), so coming back reopens the saved chat
  via `session/load` (history replays; an unsent composer draft is not kept).
  A panel with a turn still running is kept until that turn ends and a later
  switch. After a restart the active chat reopens the same way. Verified end to end against
  the real adapter on Linux (read + shell tool turn; load replays and the
  model keeps context; resume does not replay).
- **System tray:** Isengard registers a tray icon (`src/tray.rs`,
  `app/tray.rs`) with **Take Screenshot** (Region, current delay, raises the
  window once the shot is ready; with no window open nothing is opened until
  the shot is taken, then a window opens on the editor — Esc opens none), **Show Isengard**, **New Window** (another process; the Windows / Linux stand-in for the Dock menu), **Open Folder…**, **Check
  for Updates…**, **Quit Isengard**; on Windows and Linux a left click shows the
  window. macOS / Windows use `tray-icon`; Linux uses `ksni` (StatusNotifierItem),
  so stock GNOME shows nothing without the AppIndicator extension (logged, no
  error). The tray belongs to the process (`start_tray` in `main.rs`): closing the last window keeps Isengard running in the tray (when a tray exists; otherwise it quits); a tray pick with no window of its own is first forwarded to the window process focused last (`instance::forward_tray`; each window `touch`es its registry entry on focus), and only opens a fresh window when none answers; **Quit** exits. Only one running Isengard shows the icon (`tray::claim`, a file lock in the data dir); the others retry every 5 s and take it over when the owner quits.
  **macOS Dock:** right-click the icon → **New Window** starts another process
  (`open -n` on the `.app`; `NewWindow` action, works with no window open);
  clicking the icon with every window closed opens a fresh one (`on_reopen`).
  **All platforms:** a process kept alive only by the tray registers
  `<pid>.windowless` (`main.rs::park`, `instance::wake_windowless`); launching
  Isengard with no path wakes it to open a window instead of starting a second
  process (a launch with a folder still goes to whoever has it open).
  Checked on Linux: the item registers on the D-Bus watcher with title and the
  five menu labels; clicking entries and the macOS / Windows backends were not
  run (Windows type-checked in a scratch crate only).
- **Screenshot (macOS, Windows, Linux):** camera button on the left of the status bar
  → popover with **Region** (macOS only), **Display** and **Window** rows
  (left-aligned) plus a **Delay**
  (None / 3s / 5s / 10s, kept in memory only). During a delay the button shows
  the seconds left; clicking it cancels. After the capture a **Screenshot**
  dialog opens with **Pen** (fixed red, drag to draw; selected when the editor opens), **Undo** (last stroke),
  **Crop** (drag a rectangle → Apply crop). The image is **copied to the OS
  clipboard automatically** on capture and again after every edit (stroke
  finished, Undo, Apply crop); the PNG encode runs off the UI thread and a
  newer edit supersedes an older one still encoding. The footer **Copy** button
  (next to Close) is a manual copy that also applies a pending crop selection,
  then closes the dialog. **Region → Draw a rectangle** is the OS's own
  selection UI (`screencapture -i -s`, `shot::capture_region`): it dims the
  screen and captures only after you drag, so nothing is frozen and cropped;
  Esc cancels and opens nothing. With a delay, the countdown runs first and
  the selection UI appears after it. On **Windows** the row launches Snipping Tool
  (`ms-screenclip:`), which returns the shot only on the clipboard, so
  `capture_region` waits up to 60 s for a *new* clipboard image (`arboard`) and
  treats none as cancelled — written and type-checked for Windows only, never
  run on one; the macOS selection UI has not been run by hand either. **Linux** shows only
  **Region → Choose with the system dialog**: it calls the xdg-desktop-portal
  Screenshot API (`ashpd`, interactive) so the desktop's own screen / window /
  region picker appears; Display and Window lists are hidden (Wayland can't
  enumerate them). The portal's file is read and deleted. Checked: the portal
  is present on GNOME / Wayland and the build + tests pass; the dialog itself
  was not driven by hand. Menu rows are `java_menu::menu_row` (Kit's label `Button` centres its text).
On macOS Window rows only list apps with a Dock icon (the Dock, Notification
Center, Control Center etc. are background apps and are left out) and skip
minimized, tiny and untitled
  windows. Capture is `xcap` (`src/screenshot.rs`, pixel work
  unit-tested; `app/screenshot.rs`, UI test
  `screenshot_menu_sets_delay_and_editor_copies_an_image`). **Linux (Wayland)
  cannot raise a window without an activation token**: the tray (GNOME
  AppIndicator extension, KDE) hands one over with each menu click, `tray.rs`
  reads it (`ksni::current_xdg_activation_token`, short retry) into
  `tray::Pick`, and it is carried through the capture to `app::raise_window` ->
  `notify::raise` (`xdg_activation_v1`). If the window is still unfocused 700 ms
  after the capture (no token, or refused), a "Screenshot ready" notification is
  posted as a fallback; clicking it raises Isengard (`notify::alert_and_raise`).
  **macOS / Windows:** `activate_window` alone can leave the window behind
  other apps once the OS refuses focus to a background app, so every tray / wake /
  screenshot raise goes through `app::raise_window` (`cx.activate(true)` +
  `notify::raise`, which also does `orderFrontRegardless` on macOS and a
  TOPMOST -> NOTOPMOST `SetWindowPos` on Windows). Verified: unit / UI tests,
  Linux build; the Windows and macOS code was **not compiled or run** (no mingw
  windres / no Mac here) and the real tray click on Wayland was not driven (an
  installed Isengard owned the tray). Gaps: **Linux has no
  Display / Window capture** (`xcap` links pipewire there, which needs
  `libpipewire-dev` + clang in the Linux build; other Unixes still show "not
  supported"); macOS needs the Screen
  Recording permission (a build run with `cargo run` is granted to the terminal
  app, and without it the shot shows only the wallpaper); a fixed 250 ms pause
  before every capture hides the closed menu, so the editor itself is visible
  in display shots unless you use a delay and switch away; no Save to file,
  pen color / width, redo, or selection move / resize; mouse drawing (pen /
  crop drags) has no headless test. Windows not run.
- **Updates (Linux, macOS, Windows):** checks GitHub releases at startup (≤ once
  a day; opt out with `updates.check: false`) and via Isengard > Check for
  Updates…. Dialog: Skip this version / Later / Update now. Self-installed
  copies (writable dir) download, verify (minisign signature + SHA-256) and
  swap in place, then offer Restart now (unsaved-changes prompt first;
  workspace reopens). On macOS an `Isengard.app` in a writable folder (e.g.
  `/Applications`) swaps the whole bundle (no password, no Gatekeeper prompt).
  Windows portable install renames the running `.exe` and its loaded CRT DLLs aside (`*.old`) and replaces them; the next launch deletes every `*.old` beside the exe, retrying in the background (every 2 s for a minute) while the old process still holds them.
  RPM/DEB installs download + verify, then **Install now** asks for the sudo
  password in a masked dialog, runs `sudo -S <manager> install -y <file>` with
  live output (wrong password re-asks) and restarts into the new binary; Copy
  command / Open in terminal remain as fallbacks. Dev builds and `/usr/local`
  installs only link to the release page. **Needs one-time release setup:**
  `minisign -G`, secrets `MINISIGN_KEY` / `MINISIGN_PASSWORD`, public key into
  `update::PUBLIC_KEY` — until then the updater never installs.
- **Chrome:** native macOS menu bar; in-window `AppMenuBar` on Windows/Linux
  (Isengard = About + Check for Updates only; File only with a folder/workspace open; no Edit / View menus — other actions are
  shortcut-only) — see design. Status bar while a workspace is
  open (panel toggles; Ln·Col when a file tab is active).
  Notifications bottom-right. Logo on welcome + platform app icon (see
  architecture Development setup / icon matrix). Main window size/position
  (+ maximized) restored from `config.json` on launch.
- **Theme:** JetBrains Mono Nerd Font; **rounded corners** (`radius` 8 / `radius_lg` 12; sidebar, editor, terminal, agent panel are separate rounded cards 4px apart; the title bar and status bar stay flat, see design); **rounded window frame** when the app draws its own (GNOME / Wayland); **OS title bar** on every platform (GNOME/Wayland has no server-side decorations, so the app draws its own there — see design); **dark mode only**;
  editor font-size zoom.

## Known issues / TODO

- Failure sound in shell tabs needs our `OSC 133` hooks: none on Windows
  (PowerShell / cmd / Git Bash) and none for macOS bash (login shell, no
  `--rcfile`); other shells (nu, …) are not hooked either. Task tabs and the
  agent still play it. zsh / fish hooks were not run (not installed on the dev
  machine). A user `PS0` / `PROMPT_COMMAND` reset after `~/.bashrc` would drop
  them.
- Large files: over 256 KB (e.g. `pnpm-lock.yaml`) no language server and no
  indent guides; over 1 MiB also no highlighting (`MAX_HIGHLIGHT_BYTES`, vendored
  Kit). Without that cap a 20 MB SQL dump took the editor to 2.3 GB (220 MB
  peak with it), and a 174 MB one is the likely cause of an 11.6 GB report. The
  whole text is still read on the UI thread. Reported to freeze the app;
  not reproduced headless or on open, so whether the language server was the
  cause is unconfirmed. If it still stalls, profile scrolling and typing in the
  real window (`large_file_baseline` is the starting point).
- Java: jdtls still writes error-stub classes into `target/classes` when a build
  has unresolved types (no jdtls option stops it). Running a Maven task from
  the app auto-prepends `clean` when it finds stubs in the build folder; stubs
  in sibling modules already installed in the local repo need a clean install.
- Agent process switch in the panel — still deferred (one agent today; change
  via `config.json`). See Roadmap.
- Bun: only the Claude adapter is verified on Bun; npm-packaged language
  servers are untested there. Windows `.cmd` shims are not rewritten to Bun
  yet. `bun fmt` has no timeout.
- Agent OS notification + sound on Windows: written, not yet run on a real PC;
  the toast carries PowerShell's name and clicking it does not raise the window.
- Windows: the agent (ACP) subprocess is spawned inside the SDK, not via
  `process::command`; unverified whether it flashes a console window.
- Terminal scrollback UI is still minimal.
- Java: jdtls starts as soon as a Java folder opens (costs memory even if
  you only browse), so the first hover / completion may still wait for the
  import (~7 s warm). A
  crashed jdtls is not restarted automatically (the status-bar Restart is
  manual) and Restart in the LSP popover restarts every server. Services with
  the same class name in different folders look identical in the menu (no
  tooltip on plain rows); Java 21 instance `void main()` is not detected as
  runnable; run configurations have no env / VM options / working dir;
  plain terminal tabs opened before a JDK pick keep their old `JAVA_HOME`.
  Untested: Windows `.cmd` launchers, macOS, Gradle projects, Kotlin / Groovy,
  JDK-21-only machines, multi-root Java, annotation processors other than
  MapStruct, and the editor's own hover / completion / rename UI against a
  real jdtls (see the Java roadmap).
- Windows installer / updater: not yet smoke-tested on a clean PC (needs a
  second release to exercise update-to). v0.2.12’s `+crt-static` linked but
  crashed on open; shipping CRT DLLs beside the exe instead (from v0.2.13).
  v0.2.12–v0.2.15 panicked on open on any PC without Bun (the Set up Bun
  dialog opened inside `IsengardApp::new`, before the window Root existed);
  fixed in v0.2.16 by deferring it, **confirmed starting on a Windows 10 PC**.
  Anything that opens a dialog or toast must not run synchronously in `new`
  (`window.defer` it). Windows builds write
  `%LOCALAPPDATA%\isengard\isengard.log` (info logs + panic backtrace). Still
  to smoke-test on Windows (the updater from ≤ v0.2.17 fails on the loaded CRT
  DLLs; fixed after, so that one jump needs a manual reinstall): Bun install, agent panel (console flash?),
  terminal, LSP Install, and the updater (needs a later release).

UI test coverage is an agent rule
([`.cursor/rules/ui-test-coverage.mdc`](../.cursor/rules/ui-test-coverage.mdc)),
not a product TODO. License is **GPL-3.0-only** — see
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Release

- **v0.3.27 — Linux + macOS + Windows** (Linux `.deb` / `.rpm` / tarball via
  `scripts/package-linux.sh`; macOS universal `.dmg` / tarball via
  `scripts/package-macos.sh`; Windows x86_64 `.zip` via
  `scripts/package-windows.ps1`; all from
  [`.github/workflows/release.yml`](../.github/workflows/release.yml)).
  Tag must match `Cargo.toml`; notes at `docs/releases/<tag>.md`. App id
  `app.isengard.edtir`.
- **Windows (first release v0.1.12):** `scripts/package-windows.ps1` +
  `windows` CI job + `scripts/install-windows.ps1` + in-app updater
  (`InstallKind::WinExe`); unsigned (see [architecture.md](architecture.md)).
  Still needs a smoke test on a clean PC (updater needs a second release to
  update to). Only x86_64. CRT DLLs ship in the zip (not `+crt-static`).
- **macOS:** no Apple Developer ID (see [architecture.md](architecture.md) for
  the signing / Gatekeeper trade-offs); signed with the self-signed cert from
  secrets `MACOS_CERT_P12` / `MACOS_CERT_PASSWORD`. The CI keychain-trust step
  and the x86_64 cross-build ran in the v0.1.10 release (arm64 verified on a
  real Mac; the Intel half has not been run on an Intel Mac). Since v0.3.38 CI
  builds on `macos-15-intel` and cross-compiles arm64; that arm64 binary still
  needs a launch check on Apple Silicon.
- Notes: [docs/releases/v0.3.27.md](releases/v0.3.27.md). Human install:
  root [README.md](../README.md).

## Roadmap

Agent panel v1 is done (Claude via ACP, settings, Opus Plan, silent utility
jobs, multi-root, session restore). Claude stays the default “already
configured” path. The Cursor Agent integration (app-local CLI install,
Claude↔Cursor picker / switch, `cursor/create_plan` plan card, parameterized
model picker) was removed; other ACP agents still run via `agent.command`.

### Java (IntelliJ-lite) — phased

Goal: use Isengard instead of IntelliJ for day-to-day Spring / Maven work
(IntelliJ's RAM is the reason). Phase 0 is what exists; everything else is
**todo** unless marked.

| Phase | Goal | Status |
| --- | --- | --- |
| **0** | jdtls trustworthy on a real project: baseline (import, RSS, no repo pollution), Lombok agent, import progress, reload on pom / Java changes + Reload project, crash detection + Restart + Clean index, 15 editor-job checks, library sources (`jdt://`) | **done** (see the Java block above; ignored tests `jdtls_baseline`, `jdtls_features`, `go_to_definition_with_real_jdtls`) |
| **0b** | Finish verifying Phase 0 by hand and in tests: hover card, completion popup, rename dialog and **cross-file rename** through the real UI; format-on-save's first-save diff noise; start jdtls when the Java folder opens (prewarm); JDK-21-only machine; Windows / macOS launchers; Gradle; Kotlin / Groovy; multi-root Java; annotation processors beyond MapStruct; OOM guidance (`java.jdtls_xmx`) | **todo** |
| **0c** | Project structure in the tree: module / source-root / package icons, New ▸ Java types, package, Maven / Gradle / Spring module, Run / Copy Qualified Name on `.java`, move / rename keeps `package` + imports consistent | **done** (unit + UI tested and clicked through by hand on a real multi-module Spring project; text-based refactor, not jdtls `willRenameFiles`) |
| **1** | Daily-driver gaps: **Problems panel**; **find-usages panel** (references); **go to class / symbol** box (`workspace/symbol`); **outline** view (`documentSymbol`); generate-code actions (getters, constructors, `toString`, `equals`) and Organize Imports reachable from a shortcut / menu; run-configuration depth (env vars, VM options, program args, working dir, Spring profile, Maven profiles, skip-tests toggle); clickable `:port` (open browser / Swagger); disambiguate same-named services (tooltip with module); Restart for non-service tasks; persist the accordion's open state; auto-restart jdtls after a crash (with back-off) and restart only the failed server | **todo** (language-server side already answers most of these) |
| **2** | **Test runner**: run a test class / method (gutter or menu), JUnit results tree with output, re-run failed | **todo** |
| **3** | **Debugger**: DAP client, `java-debug` plugin in jdtls (`java.debug.startDebugSession`), breakpoints in the editor gutter (needs a patch to the vendored Kit `Editor`: no gutter-click / breakpoint hook today), debug panel (call stack, variables, watches, step controls), Run/Debug icons next to `main` | **todo** (large; own project) |
| **4** | Spring and containers: Spring Boot language server for `application.yml` / `.properties` completion; endpoints list (`@RequestMapping` routes); `.http` file runner; Docker Compose up / down panel (the pod use case beyond running several instances) | **todo** |

Deliberately not planned: database client (use DBeaver), profiler /
coverage, UML diagrams, Local History (git covers it).

### Other deferred

- (none beyond the table above)
