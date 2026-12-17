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
preferences-show-branch-arrows-description = Jumps within a function, drawn beside the addresses. Hidden in narrow views.

preferences-analysis-description = Applies to analysis and decompilation started from now on.
preferences-signature-folder-description = Analysis uses the FLIRT (.sig) and Function ID (.fid) files in this folder and its subfolders to name library functions.
preferences-engine-processes = Engine processes
preferences-engine-path = Engine path
preferences-engine-path-description = Path of the kirin-engine executable. Leave empty to use KIRIN_ENGINE, a kirin-engine beside Kirin, or kirin-engine on the search path.
preferences-engine-path-placeholder = Search for kirin-engine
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

preferences-server = MCP Server
preferences-server-description = Expose open programs to local AI agents (MCP) and scripts over loopback (127.0.0.1).
preferences-server-connection = Connection
preferences-server-enable = Enable local server
preferences-server-enable-description = Listen on 127.0.0.1 with a persisted Bearer token. Off by default.
preferences-server-read-only = Read-only mode
preferences-server-read-only-description = Block write tools that rename symbols, add comments, define types, or edit functions. Takes effect immediately.
preferences-server-port = Port
preferences-server-port-description = Preferred loopback port (default { $default }). Use 0 to pick an available port automatically.
preferences-server-client = Client setup
preferences-server-status = Status
preferences-server-status-stopped = Server is stopped.
preferences-server-status-running = Listening on { $url } (RPC: { $rpc })
preferences-server-status-failed = Could not start server: { $reason }
preferences-server-copy-config = Copy MCP config
preferences-server-copied = Copied
preferences-server-token = Bearer token
preferences-server-token-stopped = Start the server to view or copy the Bearer token.
preferences-server-token-show = Show
preferences-server-token-hide = Hide
preferences-server-token-copy = Copy
preferences-server-token-regenerate = Regenerate
preferences-server-stdio = Stdio bridge
preferences-server-stdio-description = Run `kirin mcp` as a stdio MCP server in any MCP client — reads server.json automatically with no port or token config.
preferences-server-stdio-copy = Copy command
status-server-read-only = MCP :{ $port } (RO)
status-server-read-write = MCP :{ $port } (RW)
status-server-error = MCP error
status-server-stopped = MCP
status-server-connected = MCP · { $count }
status-server-popover-stopped = Stopped
status-server-popover-listening = Listening
status-server-popover-connected = { $count } connected
status-server-popover-error = Error
status-server-popover-enable = Enable server
status-server-popover-read-only = Read-only mode
status-server-popover-clients = Connected clients
status-server-popover-waiting = Waiting for clients…
status-server-popover-settings = Open MCP Server preferences
status-server-popover-copy-config = Copy config
status-server-popover-copy-token = Copy token
