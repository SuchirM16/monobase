# Architecture & Implementation Guide

Developer reference for the `mono` codebase. This explains how the code is
structured, where the real logic lives, what's boilerplate, and the key
algorithms and design decisions behind each piece.

The entire implementation lives in a single file: `src/main.rs` (~2,700 lines),
organized into 19 monobase sections. The tool dogfoods its own format.

## Section Map

A reading guide — what each section does and whether it's interesting or
mechanical.

| Section | Lines | Role |
|---------|-------|------|
| `imports` | 6-21 | **Boilerplate.** Standard `use` declarations. |
| `cli_types` | 22-124 | **Boilerplate.** Clap derive structs. Pure declaration, no logic. |
| `data_model` | 126-233 | **Important.** Core types everything else operates on. Read this first. |
| `function_model` | 235-266 | **Important.** The function index types — small but foundational. |
| `validation_types` | 268-287 | **Mechanical.** Two simple types for diagnostics. |
| `error_types` | 289-390 | **Mostly mechanical.** Error enum, `Display` impl, `From` impls. The interesting bit is `find_closest`/`edit_distance` for typo suggestions. |
| `regex_patterns` | 392-501 | **Important.** All regex patterns and exclusion lists. Where parser tuning happens. |
| `parser` | 504-716 | **Core algorithm.** The section parser state machine. Read carefully. |
| `function_indexer` | 718-874 | **Core algorithm.** Function extraction and call-site detection. The most complex analysis code. |
| `output_helpers` | 877-1007 | **Infrastructure.** ANSI colors, pager spawning, syntax highlighting, formatting helpers. |
| `cmd_toc` | 1009-1107 | **Simple command.** Filter-and-format over parsed sections. |
| `cmd_show` | 1109-1184 | **Simple command.** Lookup and display with line gutters. |
| `cmd_context` | 1186-1386 | **Complex command.** The "killer feature" — ties parser + indexer + output together. |
| `cmd_edit` | 1388-1695 | **Complex command.** Most I/O-heavy code. Temp files, editor invocation, atomic write-back, conflict detection. |
| `cmd_search` | 1697-1831 | **Simple command.** String/regex matching grouped by section. |
| `cmd_validate` | 1833-2174 | **Medium command.** 8 different validation checks including cycle detection. |
| `cmd_init` | 2176-2248 | **Trivial command.** Writes a template file. |
| `main_dispatch` | 2251-2308 | **Boilerplate.** Clap parse + match dispatch. |
| `tests` | 2310-2694 | **Tests.** 16 unit tests covering parser, indexer, and utilities. |

If you're orienting yourself, read in this order: `data_model` →
`function_model` → `regex_patterns` → `parser` → `function_indexer` →
`cmd_context`. That traces the full pipeline from raw text to the annotated
context view.

---

## Data Flow

Every command follows the same pipeline:

```
source file (.rs)
    │
    ▼
parse_file()          →  MonoFile { header, sections[], raw_lines[] }
    │
    ▼ (if needed)
build_function_index()  →  FunctionIndex { definitions[], call_sites[] }
    │
    ▼
cmd_*()               →  formatted output (plain or JSON)
    │
    ▼
output_with_pager()   →  terminal / $PAGER / stdout
```

The parser always runs. The function indexer only runs for commands that need
dependency information (`context`, `edit --context`, `validate`). Commands
that only need section metadata (`toc`, `show`, `search`) skip the indexer
entirely.

The `MonoFile` struct holds everything: the parsed header, a `Vec<Section>`
with metadata and line ranges, and the raw file lines for body extraction.
Section bodies are not stored separately — they're referenced by line range
into `raw_lines`. This avoids copying and keeps the original line numbering
intact.

---

## The Parser (`parser` section, lines 504-716)

### Algorithm

A single-pass line-by-line state machine over `Vec<String>`. Two phases
in one loop:

**Phase 1 — File header** (lines 532-560): Scans from line 0 looking for
`//# mono <version>`. Once found, consumes subsequent `//# key: value` lines
for `name`, `lang`, `description`. Stops at the first non-`//#` line and
records `header_end_line`.

**Phase 2 — Sections** (lines 578-626): Starting from `header_end_line`,
scans for section markers (`//#[name]`). Uses a `SectionBuilder` (lines
636-715) to accumulate metadata fields while in the section header, then
transitions to body mode at the first non-`//#` line. Each section records:

- `marker_line` — the `//#[name]` line (0-indexed)
- `body_start_line` — first line after the metadata fields
- `body_end_line` — the line where the next section starts, or EOF

A section's body is the half-open range `raw_lines[body_start_line..body_end_line]`.
No body text is copied during parsing — just line numbers.

Inline annotations (`//# @tag: text`) are detected during the body phase
and attached to the current section.

### Two entry points

`parse_file(path)` reads from disk. `parse_content(path, content)` parses
from a string. Tests use `parse_content` directly with embedded examples to
avoid filesystem access.

### Key detail: the `SectionBuilder`

The builder pattern exists because section metadata arrives incrementally
(one field per line) and the section isn't complete until the next marker
or EOF. `SectionBuilder.finalize(next_line)` converts it to an immutable
`Section`.

### Known limitation

The parser is line-based and does not understand string literal boundaries.
If a `//#[name]` pattern appears inside a raw string literal (like in the
test data), the parser will treat it as a real section marker. This doesn't
affect real-world usage since monobase annotations won't appear in string
literals, but it means the tool produces extra phantom sections when parsing
its own test suite.

---

## The Function Indexer (`function_indexer` section, lines 718-874)

This is the most algorithmically interesting part of the codebase. It does
two things: extract function definitions and detect call sites.

### Function definition extraction (lines 753-795)

For each section body, iterates line by line and matches against two regexes:

**`re_impl_block`** — Detects `impl Type {` and `impl Trait for Type {`.
Records `current_impl_type` and the brace depth at which the impl block opened.

**`re_fn_def`** — Detects function definitions. The regex (defined in
`regex_patterns` at line 422) handles:
- `fn name()`
- `pub fn name()`
- `pub(crate) fn name()`
- `async fn name()`
- Generics: `fn name<'a, T: Trait>()`
- Return types: `-> Result<T, E>`

Capture groups: group 4 is the function name, group 6 is params, group 7 is
return type. The full signature is reconstructed from these captures.

**Important regex gotcha:** The `re_fn_def` and `re_impl_block` regexes use
`(?x)` verbose mode. In Rust's `regex` crate, verbose mode ignores literal
spaces _everywhere_, including inside character classes. The leading indent
pattern must be `[\ \t]*` (escaped space), not `[ \t]*`. This was a bug in
the initial implementation.

### Brace depth tracking (lines 797-822)

A simple character-by-character brace counter determines when `impl` and `fn`
scopes end. The indexer maintains two scope levels:

- `impl_brace_depth` — set when `impl` is encountered. When brace depth
  returns to this level, `current_impl_type` resets.
- `fn_brace_depth` — set when `fn` is encountered. When brace depth returns
  to this level, `current_fn` resets.

This lets the indexer know (a) whether a function is a method inside an impl
block, and (b) which function a call site is inside of.

**Known limitation:** Brace counting is approximate — braces inside string
literals or comments will throw it off. The spec explicitly accepts this for
Phase 1. The comment-line skip at line 749 (`trimmed.starts_with("//")`)
handles the most common case but doesn't cover block comments or braces
inside string literals.

### Call site detection (lines 824-855)

After function and impl detection, every remaining non-definition line is
scanned for call patterns:

- **Function calls**: `\b(\w+)\s*\(` — a word followed by `(`. Matches
  `parse_url(`, `Config::new(`, etc.
- **Method calls**: `\.(\w+)\s*\(` — a dot, then a word, then `(`. Matches
  `.contains(`, `.unwrap_or(`, etc.

Both patterns produce false positives aggressively. The filtering strategy is
exclusion lists:

- `RUST_KEYWORDS` (line 479) — 38 Rust keywords that look like function calls
  in patterns like `if(`, `for(`.
- `RUST_COMMON_MACROS` (line 486) — 17 standard macros (`println!`, `vec!`,
  etc.) that aren't interesting as dependencies.
- `RUST_COMMON_METHODS` (line 491) — ~80 common stdlib methods (`.clone()`,
  `.unwrap()`, `.iter()`, etc.) excluded from method call detection.

These lists are the primary tuning point for call site quality. If the indexer
reports too many noisy dependencies, add entries to the relevant list.

### Resolution: call sites to sections

`build_fn_to_section_map()` (line 865) builds a `HashMap<String, String>`
mapping function name → section name from `FunctionIndex.definitions`. Call
sites are resolved against this map. Unresolved call sites (stdlib, external
crates) are silently ignored — they just don't appear in the dependency output.

`get_fn_def()` (line 873) does a linear scan of definitions by name. Fine for
the file sizes this tool targets.

---

## The `context` Command (`cmd_context`, lines 1186-1386)

The most complex command. Here's how it assembles the output:

1. Parse file and build function index.
2. Collect all `CallSite` entries where `section_name` matches the target,
   minus any in the `--exclude` set.
3. Build a `line_annotations` map: `HashMap<usize, Vec<String>>` mapping
   source line numbers to annotation strings like `"search [section: search]"`.
4. Collect unique dependency names (preserving discovery order).
5. Render the section body. For each line, check the annotations map — if
   present, append `// → ...` in dim text.
6. Render the dependency block based on `--depth`:
   - Depth 0: nothing.
   - Depth 1: signature-only list. For each dependency, look up its
     `FunctionDef.full_signature` and format a `▶ name [section] signature`
     line.
   - Depth 2 (or `--expand`): full body. Look up the section containing the
     function definition and print all its body lines.

The JSON output path (lines 1253-1303) produces the same data as a structured
object instead of formatted text. Both paths share the same resolution logic.

---

## The `edit` Command (`cmd_edit`, lines 1388-1695)

The most I/O-heavy command. The flow:

### 1. Snapshot (lines 1419-1422)

Before anything else, record the source file's byte content hash and mtime.
`simple_hash()` (line 1691) uses Rust's `DefaultHasher` (SipHash) — not
cryptographic, but sufficient for detecting whether content changed.

### 2. Build temp file content (lines 1424-1476)

Three modes:

- **Single section, no context:** Just the body lines, clean code.
- **Single section, with `--context`:** A read-only reference block
  (dependency signatures as comments) above a `// ── mono:edit ──` separator,
  then the body.
- **Multiple sections:** Each section's body separated by
  `// ── mono:section <name> ──` markers.

### 3. Editor invocation (lines 1504-1517)

Spawns `$EDITOR` (then `$VISUAL`, then `vi`) with the temp file path. The
`split_whitespace` parsing handles editors with arguments (e.g.,
`EDITOR="code --wait"`). Blocks until the editor exits.

### 4. Read-back (lines 1519-1526, 1606-1671)

`parse_edited_content()` handles three cases:

- **With context:** Find the `mono:edit` marker line, discard everything
  above it, return the rest as the edited body.
- **Single section:** Return all lines as the body.
- **Multiple sections:** Split on `// ── mono:section <name> ──` markers,
  validate all expected sections are present.

### 5. Conflict detection (lines 1528-1543)

Re-read the source file's mtime and hash. If both differ from the snapshot,
abort and preserve the temp file (via `temp.keep()`) so the user's work isn't
lost.

The double-check (mtime AND hash) prevents false positives from metadata-only
changes that update mtime without changing content.

### 6. Atomic write-back (lines 1548-1593)

Build the new file by interleaving: copy original lines up to the section's
`body_start_line`, insert edited lines, skip to `body_end_line`, repeat for
each section. Sections are sorted by `body_start_line` for in-order processing.

Write to a `NamedTempFile` in the same directory (same filesystem), then call
`.persist(file)` which does an atomic `rename(2)`. This ensures no partial
writes on crash.

The last-line handling (lines 1580-1591) preserves the original file's
trailing newline behavior.

---

## The `validate` Command (`cmd_validate`, lines 1833-2174)

Runs 8 independent checks and collects `Diagnostic` entries:

1. **Header validation** — warns if `name` field is missing.
2. **Duplicate section names** — uses a `HashMap<&str, Vec<usize>>` to find
   names that appear more than once.
3. **Missing type field** — for each section, scans the header line range
   for a `//# type:` line. Reports if absent.
4. **Broken `uses` references** — checks each entry in every section's `uses`
   against the set of all section names. Cross-file references (`file:section`)
   are noted but not validated.
5. **Cycle detection** — DFS with three-color marking (white/gray/black).
   `detect_cycles()` (line 2104) builds an adjacency list from `uses`
   declarations and runs DFS from each unvisited node. When DFS revisits a
   gray (in-stack) node, the current stack from that node to the top is
   recorded as a cycle. Returns `Vec<Vec<String>>` — each inner vec is the
   cycle path.
6. **Section size warnings** — counts `body_end_line - body_start_line` per
   section.
7. **Stale dependencies** — for each section, collects all section names
   reached by resolving its call sites through the function-to-section map.
   If a `uses` entry refers to a section with no detected calls, it's flagged
   as possibly stale.
8. **Missing declarations** — the inverse: if call sites resolve to a section
   not listed in `uses`, flag as undeclared dependency.

Checks 7 and 8 rely on the function indexer and are informational — the call
site detection has false negatives (macros, trait methods, closures), so
stale/undeclared results are "possibly" rather than "definitely."

---

## Output Infrastructure (`output_helpers`, lines 877-1007)

### Color

Uses raw ANSI escape codes (8 constants, line 883-890). No external crate.

`use_color()` checks: `--no-color` flag, `OutputFormat::Json`, `NO_COLOR`
env var, and `atty_stdout()`.

Terminal detection uses a direct `extern "C"` FFI call to `isatty(1)` (lines
902-912), avoiding a dependency on the `libc` or `is-terminal` crates.

### Syntax highlighting

`highlight_rust_line()` (line 914) does two-pass highlighting:

1. **Comment detection:** `find_comment_start()` (line 938) walks the line
   byte-by-byte, tracking `in_string` state to avoid matching `//` inside
   string literals. If found, the code portion gets keyword highlighting
   and the comment portion gets green.
2. **Keyword highlighting:** A single regex (`re_highlight_keywords`, line 469)
   matches ~40 Rust keywords and wraps them in blue+bold ANSI codes via
   `replace_all`.

This is deliberately crude — no lexer, no token-level awareness. It handles
keywords and comments well, miscolors some edge cases (keywords inside strings,
raw strings with `//`), and is ~30 lines of code total.

### Pager

`output_with_pager()` (line 954) follows the standard Unix pattern:

1. Skip paging for JSON, `--no-pager`, or non-terminal stdout.
2. Parse `$PAGER` (default `less -RF`) into command + args.
3. Spawn child process with piped stdin, write content, wait.
4. Fallback: if spawn fails, print directly.

The `-R` flag passes ANSI codes through. The `-F` flag makes less quit
immediately if content fits on one screen, eliminating the need to detect
terminal height.

### Formatting helpers

`section_header_line()` (line 990) builds the `── name (type) ── file:L1-L2 ──`
header. `format_line_gutter()` (line 1004) builds the `  42 │ ` gutter prefix
with dimmed styling.

---

## Error Handling (`error_types`, lines 289-390)

`MonoError` is a standard Rust error enum with `Display`, `Error`, and `From`
impls for `io::Error` and `regex::Error`. All `cmd_*` functions return
`Result<(), MonoError>`, and `main()` prints the error and exits with code 1.

The `SectionNotFound` variant carries `available: Vec<String>` — the list of
all section names in the file. The `Display` impl calls `find_closest()` which
runs Levenshtein edit distance (standard DP implementation, line 365) against
all candidates. If any name is within edit distance 3, it suggests the closest
match ("did you mean ...?"). Otherwise it dumps the full available list.

---

## What's Boilerplate

These sections exist but contain no interesting logic:

- **`imports`** — Standard `use` declarations.
- **`cli_types`** — Clap derive macros generate all the parsing. The only
  design choice is which flags are `global = true` (format, no-color, no-pager).
- **`validation_types`** — Two structs (`Diagnostic`, `DiagnosticLevel`).
- **`main_dispatch`** — `Cli::parse()` then a match statement dispatching to
  `cmd_*` functions. Zero logic.
- **`cmd_init`** — Writes a hardcoded template string to a file. The only
  check is "does the file already exist."

---

## Testing (`tests` section, lines 2310-2694)

All tests operate on in-memory data via `parse_content()` — no filesystem
access except for what the `tempfile` crate handles internally.

The test fixture is `MINIGREP_EXAMPLE` (line 2317), a ~130-line raw string
containing the complete minigrep example from the spec. This exercises: file
header parsing, 8 sections of varying types, `uses` declarations, tags,
briefs, function definitions (including `impl` methods), and call sites.

Tests are grouped by subsystem:

- `test_parse_header`, `test_parse_sections`, `test_section_types`,
  `test_section_uses`, `test_section_tags`, `test_section_brief` — Parser
  correctness on the minigrep fixture.
- `test_function_index_definitions`, `test_function_index_methods`,
  `test_function_call_sites` — Function indexer correctness.
- `test_not_a_monobase_file` — Error path for non-monobase input.
- `test_edit_distance`, `test_find_comment_start`,
  `test_parse_section_edit_marker` — Utility function correctness.
- `test_cycle_detection`, `test_no_cycles` — Cycle detection with
  hand-constructed section graphs.
- `test_section_type_parsing` — `SectionType::from_str_loose` behavior.

### What's not tested

- Commands (`cmd_toc`, `cmd_show`, etc.) are tested manually via `cargo run`
  against the tool's own source. They're not unit tested because they produce
  formatted terminal output that's brittle to assert against.
- The `edit` command's full flow (editor invocation, write-back) is untestable
  in a unit test context. `--dry-run` mode and `parse_edited_content()` are
  the testable seams.
- Pager integration, color output, and terminal detection are not tested.

---

## Dependencies

| Crate | What it does | Where it's used |
|-------|-------------|-----------------|
| `clap` (derive) | CLI argument parsing | `cli_types` section only |
| `regex` | Pattern matching | `regex_patterns`, `parser`, `function_indexer`, `cmd_search` |
| `serde` (derive) | Serialization derives | `#[derive(Serialize)]` on all data model types |
| `serde_json` | JSON output | Every `cmd_*` function's JSON output path |
| `tempfile` | Safe temp file creation | `cmd_edit` only |

No other external code. Terminal detection, syntax highlighting, pager
spawning, edit distance, and cycle detection are all hand-implemented.

---

## Key Design Decisions

**Line-range references instead of body copies.** Sections store
`body_start_line..body_end_line` and index into `MonoFile.raw_lines`. This
avoids duplicating file content and keeps original line numbers for display
and write-back.

**Two-level indexing.** Section-level `uses` declarations (authored intent)
and function-level call site detection (observed reality) are independent.
`validate` cross-references them. Neither is authoritative alone.

**Exclusion lists over inclusion lists.** The call site detector matches
aggressively (`\b(\w+)\s*\(`) and filters out noise via keyword/macro/method
exclusion lists. This means new user-defined functions are automatically
detected without any configuration, at the cost of some false positives.

**No incremental parsing.** The file is fully re-read and re-parsed on every
command invocation. This is fast enough for files up to ~100K lines (tens of
milliseconds) and dramatically simplifies the implementation — no caching,
no invalidation, no stale state.

**Atomic write-back via rename.** The edit command writes to a temp file in
the same directory, then calls `rename(2)` (via `NamedTempFile::persist()`).
This guarantees no partial writes. The same-directory constraint ensures the
temp file is on the same filesystem, which is required for atomic rename on
Unix.

**No `libc` crate.** Terminal detection uses a direct `extern "C"` declaration
of `isatty` rather than pulling in `libc` as a dependency. This works because
`isatty` is available on all Unix-like systems and is ABI-stable.

---

## Common Patterns

**Every command function** follows the same structure:

```rust
fn cmd_foo(file: &Path, /* args */, cli: &Cli) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    // ... command logic ...
    if matches!(cli.format, OutputFormat::Json) {
        // build and print JSON
        return Ok(());
    }
    // build plain text output string
    output_with_pager(&output, cli);
    Ok(())
}
```

The JSON path always returns early. Plain output is always built into a
`String` and sent through the pager.

**Regex compilation** uses `OnceLock<Regex>` with a function wrapper:

```rust
fn re_something() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"...").unwrap())
}
```

This compiles each regex exactly once on first use. The `unwrap()` is
acceptable because these are compile-time-constant patterns.

**Color toggling** throughout the codebase uses the pattern:

```rust
let (b, r) = if color { (BOLD, RESET) } else { ("", "") };
format!("{}text{}", b, r)
```

When color is off, `b` and `r` are empty strings, so the same format string
works for both cases without branching.
