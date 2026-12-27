PRAGMA application_id = 1263096398;
PRAGMA user_version = 4;

CREATE TABLE project_meta (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    cursor INTEGER NOT NULL CHECK (cursor >= 0)
);

INSERT INTO project_meta VALUES (1, 0, 0);

-- Files whose bytes back the project's memory, embedded so the project opens
-- on its own. Content-addressed ("sha256:<hex>"); a project may hold several.
CREATE TABLE sources (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    size INTEGER NOT NULL CHECK (size >= 0),
    bytes BLOB NOT NULL CHECK (length(bytes) = size)
) STRICT;

CREATE TABLE programs (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    processor TEXT NOT NULL,
    engine_version TEXT NOT NULL,
    -- The source file its loader interpretation reads.
    primary_source TEXT NOT NULL REFERENCES sources(id),
    -- Engine selector when this program is a member of a static-library source.
    member TEXT,
    -- JSON-encoded raw import settings for headerless binaries.
    raw_import TEXT,
    -- JSON-encoded analysis options when analyzed.
    analysis_options TEXT,
    -- 1 if the user marked this program as labeled by hand (left unanalyzed on purpose).
    analysis_manual INTEGER NOT NULL DEFAULT 0 CHECK (analysis_manual IN (0, 1))
) STRICT;

CREATE TABLE assertions (
    program TEXT NOT NULL REFERENCES programs(id) ON DELETE CASCADE,
    address_space TEXT NOT NULL,
    address BLOB NOT NULL CHECK (length(address) = 8),
    property TEXT NOT NULL,
    value TEXT NOT NULL,
    origin_kind TEXT NOT NULL CHECK (origin_kind IN ('user', 'extension', 'imported')),
    origin_source TEXT NOT NULL,
    PRIMARY KEY (program, address_space, address, property)
) WITHOUT ROWID, STRICT;

CREATE TABLE transactions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT NOT NULL
) STRICT;

CREATE TABLE changes (
    transaction_id INTEGER NOT NULL REFERENCES transactions(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    program TEXT NOT NULL REFERENCES programs(id) ON DELETE CASCADE,
    address_space TEXT NOT NULL,
    address BLOB NOT NULL CHECK (length(address) = 8),
    property TEXT NOT NULL,
    before_value TEXT,
    before_kind TEXT CHECK (before_kind IN ('user', 'extension', 'imported')),
    before_source TEXT,
    after_value TEXT,
    after_kind TEXT CHECK (after_kind IN ('user', 'extension', 'imported')),
    after_source TEXT,
    CHECK (
        (before_value IS NULL AND before_kind IS NULL AND before_source IS NULL)
        OR (before_value IS NOT NULL AND before_kind IS NOT NULL AND before_source IS NOT NULL)
    ),
    CHECK (
        (after_value IS NULL AND after_kind IS NULL AND after_source IS NULL)
        OR (after_value IS NOT NULL AND after_kind IS NOT NULL AND after_source IS NOT NULL)
    ),
    PRIMARY KEY (transaction_id, ordinal),
    UNIQUE (transaction_id, program, address_space, address, property)
) STRICT;

CREATE INDEX changes_by_location ON changes (program, address_space, address, transaction_id);

CREATE TABLE extension_data (
    namespace TEXT PRIMARY KEY,
    schema_version INTEGER NOT NULL CHECK (schema_version >= 0),
    payload TEXT NOT NULL
) STRICT;