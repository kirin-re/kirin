language-name = English

preferences-unreadable = Could not read preferences: { $reason }
preferences-unsaved = Could not save preferences: { $reason }

preferences-language = Language
preferences-language-description = Restart Kirin to use the new language.
language-system = System language

# Accessible name of the list of Preferences pages.
preferences-pages = Pages
preferences-appearance = Appearance
preferences-analysis = Analysis

preferences-program-view-description = Changes apply immediately to all program views.
preferences-linear-listing = Linear listing
preferences-show-bytes = Show bytes
preferences-show-bytes-description = Show the bytes of instructions and data.
preferences-show-comments = Show comments
preferences-show-comments-description = Show comments beside listing rows.
preferences-show-minimap = Show minimap
preferences-show-minimap-description = Show an overview of the listing that also works as a scrollbar.
preferences-show-branch-arrows = Show branch arrows
preferences-show-branch-arrows-description = Show branch arrows within a function in the gutter.

preferences-analysis-description = Applies to analysis and decompilation started from now on.
preferences-signature-folder-description = Analysis uses the FLIRT (.sig) and Function ID (.fid) files in this folder and its subfolders to name library functions.
preferences-engine-processes = Engine processes
preferences-engine-path = Engine path
preferences-engine-path-description = Path of the kirin-engine executable. Leave empty to use KIRIN_ENGINE, a kirin-engine beside Kirin, or kirin-engine on the search path.
preferences-engine-path-placeholder = Search for kirin-engine
preferences-sleigh-specs = Custom SLEIGH specs
preferences-sleigh-folder = Processor specs folder
preferences-sleigh-folder-description = Kirin loads custom processor specifications (.ldefs with .sla or .slaspec files) from this folder and compiles .slaspec sources automatically.
preferences-sleigh-folder-create-failed = Could not create the SLEIGH specs folder { $path }: { $cause }
preferences-sleigh-folder-open-failed = Could not open the SLEIGH specs folder { $path }: { $cause }
preferences-engines = Engines
preferences-engines-description = The number of engine processes that decode in the background at once. Automatic adds an engine while analysis waits for engines and removes one while results wait, up to one less than the number of cores. Only as many run as fit in memory.
# $ceiling is the most engines that the automatic setting runs at once.
preferences-engines-automatic = Automatic (up to { $ceiling })
preferences-engine-count-description = At most this many, as memory allows.
preferences-engine-memory = Memory limit
preferences-engine-memory-description = The memory that one engine process may use. Background engines that run at the same time share this limit. A process that needs more stops with an error instead of using up system memory.
# $limit is the automatic memory limit, such as "6.2 GiB now" or "40% of free memory".
preferences-engine-memory-automatic = Automatic ({ $limit })
# $size is a memory size, such as "6.2 GiB".
preferences-engine-memory-now = { $size } now
preferences-engine-memory-fallback = 40% of free memory
preferences-engine-memory-limit-description = The memory that each engine process may use.
preferences-no-memory-limit-warning = Without a limit, a large binary can use up memory and close other applications.
preferences-background-analysis = Background analysis
preferences-analysis-memory = Analysis memory
preferences-analysis-memory-description = The memory Kirin may use for decoded code before background analysis pauses. Analysis also pauses while less than a tenth of the computer's memory is free. If you resume from the status bar, analysis continues past this limit.
# $limit is the automatic memory limit, such as "9.6 GiB" or "60% of memory".
preferences-analysis-memory-automatic = Automatic (up to { $limit })
preferences-analysis-memory-fallback = 60% of memory
preferences-analysis-cache = Analysis cache
preferences-analysis-cache-description = Cached automatic analysis results stored on disk. Clearing removes saved results so programs are analyzed fresh next time.
preferences-analysis-cache-size = Using { $size } on disk.
preferences-analysis-cache-empty = The cache is empty.
preferences-clear-cache = Clear cache
preferences-clear-cache-failed = Could not clear the analysis cache: { $cause }

preferences-appearance-description = Choose colors and fonts for all windows.
preferences-theme = Theme
preferences-color-theme = Color theme
preferences-color-theme-description = Colors for the interface and syntax highlighting.
# $theme is the name of the chosen theme, and $fallback the name of the theme shown instead.
preferences-theme-unavailable = Theme { $theme } is unavailable. Kirin uses { $fallback } until it is available again.
preferences-theme-files = Theme files
preferences-theme-files-description = Add CSS theme files to the themes folder, then reload them.
preferences-reload-themes = Reload themes
preferences-fonts = Fonts
# Sample text that shows the interface font. Use a sentence that contains every letter of the
# language if there is a well-known one.
preferences-font-sample = The quick brown fox jumps over the lazy dog.
preferences-fonts-hint = Installed fonts are listed at startup. Restart Kirin after installing a font.
preferences-code-font = Code font
preferences-code-font-description = Listings, graphs, addresses, and the decompiler.
preferences-interface-font = Interface font
preferences-interface-font-description = Menus, buttons, and panel titles.
# $family is the name of the font that Kirin ships.
preferences-font-bundled = { $family } (bundled)
# The default font of the operating system. $family is its name.
preferences-font-system = System default ({ $family })
# A chosen font that is not installed. $fallback is the name of the font shown instead.
preferences-font-unavailable = { $family } (unavailable, using { $fallback })

preferences-server = Local Server
preferences-server-description = Exposes a local server for agents and scripts to remotely interact with Kirin.
preferences-server-connection = Connection
preferences-server-enable = Enable local server
preferences-server-enable-description = Listen on 127.0.0.1 and an MCP stdio backend via kirin mcp.
preferences-server-read-only = Read-only mode
preferences-server-read-only-description = Prevent agents from calling tools that edit the project.
preferences-server-port = Port
preferences-server-port-description = Preferred loopback port (default { $default }). Set this to 0 to automatically pick an available port.
preferences-server-mcp-setup = MCP setup
preferences-server-stdio = Stdio bridge
preferences-server-stdio-description = Run the kirin mcp stdio backend in any MCP client.
preferences-server-stdio-copy-command = Copy command
preferences-server-stdio-copy-config = Copy MCP config
preferences-server-http = HTTP & authentication
preferences-server-status = Status
preferences-server-status-stopped = Server is stopped.
preferences-server-status-running = Listening on { $url } (RPC: { $rpc })
preferences-server-status-failed = Could not start server: { $reason }
preferences-server-copy-config = Copy HTTP config
preferences-server-copied = Copied
preferences-server-token = Bearer token
preferences-server-token-stopped = Start the server to view or copy the Bearer token.
preferences-server-token-show = Show
preferences-server-token-hide = Hide
preferences-server-token-copy = Copy
preferences-server-token-regenerate = Regenerate
status-server-label = MCP ({ $count })
status-server-popover-stopped = Stopped
status-server-popover-listening = Listening
status-server-popover-connected = { $count } connected
status-server-popover-error = Error
status-server-popover-enable = Enable server
status-server-popover-read-only = Read-only mode
status-server-popover-clients = Connected clients
status-server-popover-waiting = Waiting for clients…
status-server-popover-settings = Open Local Server preferences
status-server-popover-disconnect = Disconnect client
status-server-popover-copy-config = Copy config
status-server-popover-copy-config-tooltip = Copy stdio MCP config for kirin mcp

## Terminal

preferences-terminal = Terminal
preferences-terminal-description = Configure the embedded terminal panel, shell environment, typography, cursor, and scrollback.
preferences-terminal-shell-section = Shell
preferences-terminal-shell = Shell executable
preferences-terminal-shell-description = Path to the shell to launch. Leave empty to use the system default shell.
preferences-terminal-shell-placeholder = System default
preferences-terminal-typography = Typography
preferences-terminal-font-family = Font family
preferences-terminal-font-family-description = Monospaced font for terminal cells. Inherits Kirin's code font by default.
preferences-terminal-font-inherit = Code font (default)
preferences-terminal-font-size = Font size
preferences-terminal-font-size-description = Size of terminal text in pixels (6 to 72).
preferences-terminal-line-height = Line height
preferences-terminal-line-height-description = Row height multiplier relative to the font's natural line height (0.8 to 2.5).
preferences-terminal-ligatures = Font ligatures
preferences-terminal-ligatures-description = Enable programming ligatures and contextual alternates when supported by the font.
preferences-terminal-builtin-glyphs = Built-in box-drawing glyphs
preferences-terminal-builtin-glyphs-description = Render box-drawing, block, and powerline glyphs as pixel-aligned vector paths.
preferences-terminal-cursor = Cursor
preferences-terminal-cursor-shape = Cursor shape
preferences-terminal-cursor-shape-description = Default cursor style when a program does not override it.
preferences-terminal-cursor-block = Block
preferences-terminal-cursor-underline = Underline
preferences-terminal-cursor-bar = Bar
preferences-terminal-blinking-cursor = Blinking cursor
preferences-terminal-blinking-cursor-description = Blink the cursor when focused unless a program overrides it.
preferences-terminal-hollow-cursor = Hollow cursor when unfocused
preferences-terminal-hollow-cursor-description = Draw an outline cursor when the terminal panel does not have focus.
preferences-terminal-behavior = Behavior
preferences-terminal-copy-on-select = Copy on select
preferences-terminal-copy-on-select-description = Automatically copy selected terminal text to the clipboard.
preferences-terminal-option-as-meta = Option / Alt as Meta
preferences-terminal-option-as-meta-description = Send an escape prefix when pressing Alt or Option with a key.
preferences-terminal-kitty-keyboard = Kitty keyboard protocol
preferences-terminal-kitty-keyboard-description = Offer disambiguated keyboard reporting to modern CLI tools and TUIs.
preferences-terminal-scrollback = Scrollback lines
preferences-terminal-scrollback-description = Maximum number of history lines kept in memory (0 to 100,000).
preferences-terminal-scroll-on-input = Scroll to bottom on input
preferences-terminal-scroll-on-input-description = Jump back to the prompt whenever you type a key.
preferences-terminal-scroll-on-output = Scroll to bottom on output
preferences-terminal-scroll-on-output-description = Jump to the bottom whenever the running program writes new output.

terminal-restart = Restart shell
terminal-exited = Shell exited.
terminal-exited-code = Shell exited with code { $code }.
terminal-spawn-failed = Could not start shell: { $error }
