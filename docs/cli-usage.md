# CLI Usage

## Global Options

These flags work with any command:

```
--format plain|json    Output format (default: plain)
--no-color             Disable ANSI color output
--no-pager             Disable piping through $PAGER
```

Color is automatically disabled when stdout is not a terminal (piped to a file
or another command), or when the `NO_COLOR` environment variable is set.

Plain output is piped through `$PAGER` (defaulting to `less -RF`) when it
exceeds the terminal height. JSON output is never paged.

---

## `mono toc` — Table of Contents

Print a table of all sections in the file.

```
mono toc <file> [--type <type>] [--tag <tag>]
```

**Examples:**

```bash
# Show all sections
mono toc project.rs

# Only function sections
mono toc project.rs --type function

# Only sections tagged "core"
mono toc project.rs --tag core

# Machine-readable output
mono toc project.rs --format json
```

**Output:**

```
  Section              Type       Brief
  ───────              ────       ─────
  imports              config     Crate-level imports.
  types                type       Configuration parsed from CLI arguments.
  search               function   Case-sensitive line search.
  main                 function   Program entrypoint.
  test_search          test       Unit tests for search functions.
```

---

## `mono show` — Show Sections

Print one or more sections with their full body, line numbers, and syntax
highlighting.

```
mono show <file> --section <names>
```

Section names are comma-separated for multiple sections.

**Examples:**

```bash
# Show one section
mono show project.rs --section search

# Show multiple sections
mono show project.rs --section search,search_insensitive

# JSON output
mono show project.rs --section search --format json
```

**Output:**

```
── search (function) ── project.rs:42-48 ──
   42 │ pub fn search<'a>(query: &str, contents: &'a str) -> Vec<&'a str> {
   43 │     contents.lines()
   44 │         .filter(|line| line.contains(query))
   45 │         .collect()
   46 │ }
```

If a section name doesn't exist, the tool suggests the closest match.

---

## `mono context` — Section with Dependencies

The primary navigation command. Shows a section's code with call sites
annotated inline, plus the signatures or bodies of its dependencies.

```
mono context <file> --section <name> [--depth 0|1|2] [--expand <fns>] [--exclude <fns>]
```

**Depth levels:**

- `--depth 0` — Section body only, no dependency information
- `--depth 1` — (default) Section body + dependency signatures listed below
- `--depth 2` — Section body + full dependency bodies expanded

**Examples:**

```bash
# Default: show section with dependency signatures
mono context project.rs --section run

# Body only, no deps
mono context project.rs --section run --depth 0

# Expand everything
mono context project.rs --section run --depth 2

# Expand only specific functions
mono context project.rs --section run --expand search

# Hide noisy dependencies
mono context project.rs --section main --exclude run,config_parse
```

**Output (depth 1):**

```
── run (function) ── project.rs:72-84 ──

pub fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let contents = fs::read_to_string(&config.filename)?;
    let results = if config.case_sensitive {
        search(&config.query, &contents)          // → search [section: search]
    } else {
        search_case_insensitive(&config.query, &contents)  // → search_case_insensitive [section: search_insensitive]
    };
    for line in results {
        println!("{}", line);
    }
    Ok(())
}

── Dependencies ──

  ▶ search                [search]              pub fn search<'a>(query: &str, contents: &'a str) -> Vec<&'a str>
  ▶ search_case_insensitive [search_insensitive]  pub fn search_case_insensitive<'a>(query: &str, contents: &'a str) -> Vec<&'a str>
```

The `// →` annotations on call sites are added by the tool — they aren't in
the source file. They show you which function is being called and which section
it lives in.

---

## `mono edit` — Focused Editing

Extract a section into a temporary file, open it in your editor, and write
changes back to the source on save.

```
mono edit <file> --section <names> [--context] [--dry-run]
```

**Workflow:**

1. `mono` extracts the section body into a temp file (`.rs` extension)
2. Opens `$EDITOR` (falls back to `$VISUAL`, then `vi`)
3. You edit normally — the temp file contains clean code, no annotations
4. On save and quit, changes are written back to the source file atomically
5. If you quit without saving, nothing changes

**Flags:**

- `--context` — Prepend read-only dependency signatures above the editable
  code. Everything above the `// ── mono:edit ──` marker is discarded on
  write-back.
- `--dry-run` — Show the temp file content that would be created, without
  opening an editor or modifying anything.

**Examples:**

```bash
# Edit a single section
mono edit project.rs --section search

# Edit with dependency context visible
mono edit project.rs --section http_get --context

# Edit multiple sections at once
mono edit project.rs --section search,search_insensitive

# Preview without editing
mono edit project.rs --section search --dry-run
```

**Multiple sections** are separated by `// ── mono:section <name> ──` markers
in the temp file. Don't delete or reorder these markers — the tool uses them
to map changes back to the right sections.

**Safety:**

- Write-back is atomic (writes to temp file, then renames over original)
- If the source file was modified externally while you were editing, the
  write-back is aborted and your edits are preserved in the temp file
- Conflict detection uses both file modification time and content hash

---

## `mono search` — Full-Text Search

Search within section bodies with results grouped by section.

```
mono search <file> <pattern> [--section <name>] [--regex]
```

**Examples:**

```bash
# Plain text search
mono search project.rs "fn parse"

# Regex search
mono search project.rs "Result<.*Error>" --regex

# Search within a specific section only
mono search project.rs "unwrap" --section main
```

**Output:**

```
── imports (config) ──
  5: use std::env;

── run (function) ──
  74:     search(&config.query, &contents)
  76:     search_case_insensitive(&config.query, &contents)

3 matches in 2 sections
```

Matching text is highlighted in the terminal output.

---

## `mono validate` — Structural Validation

Check for structural issues, broken references, dependency cycles, and other
problems.

```
mono validate <file> [--max-section-lines <n>]
```

**What it checks:**

- Missing file header
- Duplicate section names
- Missing `type` field on sections
- Broken `uses` references (referencing a section that doesn't exist)
- Dependency cycles (A depends on B depends on A)
- Section size warnings (default threshold: 200 lines, configurable)
- Stale dependencies (declared in `uses` but no function calls detected)
- Undeclared dependencies (function calls detected but section not in `uses`)

**Diagnostic levels:**

- **ERROR** — Structural problems (duplicates, broken references)
- **WARN** — Advisory issues (large sections, cycles)
- **INFO** — Suggestions (stale/undeclared deps)

The command exits with code 1 if any errors are found, 0 otherwise.

**Examples:**

```bash
# Validate with defaults
mono validate project.rs

# Custom section size threshold
mono validate project.rs --max-section-lines 300

# Machine-readable diagnostics
mono validate project.rs --format json
```

**Output:**

```
validate: project.rs

  ERROR duplicate section name: "search" (lines 24, 67)
   WARN section "run" exceeds 200 lines (247 lines)
   INFO possibly stale dependency: "types" declared in uses of "run" but no calls detected

  1 error, 1 warning, 1 info
```

---

## `mono init` — Create a New File

Scaffold a new monobase-annotated source file.

```
mono init <file> [--name <name>] [--description <desc>]
```

Creates the file with a monobase header and two starter sections (`imports`
and `main`). Refuses to overwrite existing files.

**Examples:**

```bash
# Create with defaults (name inferred from filename)
mono init my_tool.rs

# Create with explicit metadata
mono init my_tool.rs --name my_tool --description "A command-line utility"
```

**Generated file:**

```rust
//# mono 0.1
//# name: my_tool
//# lang: rust
//# description: A command-line utility

//#[imports]
//# type: config
//# brief: Crate-level imports.

//#[main]
//# type: function
//# uses: imports
//# brief: Program entrypoint.

fn main() {
    println!("Hello, monobase!");
}
```

---

## JSON Output

All commands support `--format json` for machine-readable output. JSON is
never paged and never colorized. This is the integration point for scripts
and editor plugins.

Example:

```bash
mono toc project.rs --format json | jq '.sections[].name'
```
