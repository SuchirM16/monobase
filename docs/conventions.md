# Conventions

Recommended practices for writing and organizing monobase files.

## File Structure

Structure the file like a document, not like a compiler wants it. The physical
order of sections is the **narrative order** — the order you consider most
logical for reading top to bottom.

A typical layout:

```
File header
  Imports / config sections
  Type definitions
  Core logic (functions)
  Command handlers / API surface
  Helpers and utilities
  Entrypoint (main)
  Tests
```

Put high-level architecture and public API near the top. Put implementation
details, helpers, and tests toward the bottom. Put `doc` sections wherever
they aid understanding.

## Naming Sections

Use `snake_case` for section names:

```rust
//#[http_client]       // good
//#[HttpClient]        // works but inconsistent
//#[http-client]       // invalid (hyphens not allowed)
```

Use descriptive names that indicate purpose. For related sections, use a
common prefix:

```rust
//#[db_connect]
//#[db_query]
//#[db_migrate]
```

This groups them visually in `mono toc` output and makes tag-based filtering
straightforward.

## Choosing Section Types

Pick the type that best describes the section's semantic role:

- A struct definition? `type`
- A standalone function? `function`
- An `impl` block with methods? `function` (the impl is implementing behavior)
- Constants and statics? `const`
- `use` declarations? `config`
- Test module? `test`
- Design rationale in comments? `doc`
- Feature flags or build config? `config`

When in doubt, `raw` works but prefer a specific type — it makes filtering
with `mono toc --type <type>` more useful.

## Writing `uses` Declarations

The `uses` field declares which sections this section depends on. It serves
two purposes:

1. **Documentation** — A reader immediately sees what a section relies on
2. **Validation** — `mono validate` cross-references `uses` against actual
   function calls and flags mismatches

Be intentional about what you list. The `uses` field represents **authored
intent** ("this section conceptually depends on that one"), while the function
indexer detects **observed reality** ("this function actually calls that one").
They complement each other.

```rust
//#[run]
//# type: function
//# uses: types, search, search_insensitive
```

You don't need to list transitive dependencies. If `run` uses `search` and
`search` uses `types`, `run` only needs to list `search` (unless `run` also
directly references things from `types`).

Run `mono validate` periodically to catch stale or missing declarations.

## Section Granularity

**One concept per section.** A section should be about one thing — one struct,
one function (or a small group of tightly related functions), one logical
concern.

Signs a section is too large:
- `mono validate` warns about exceeding 200 lines
- The `brief` field is hard to write because the section does multiple things
- The `uses` list is long

Signs sections are too granular:
- Many sections with 5-10 lines of trivial code
- `uses` declarations outnumber actual code lines
- The table of contents is hard to scan

There's no formula — use judgment. The default 200-line warning threshold is
configurable with `mono validate --max-section-lines`.

## Using Tags

Tags are free-form labels for filtering. Use them to create cross-cutting
categories that section types alone don't capture:

```rust
//#[http_get]
//# type: function
//# tags: networking, http, public_api

//#[tcp_connect]
//# type: function
//# tags: networking, internal

//#[test_http]
//# type: test
//# tags: networking
```

Then filter with `mono toc project.rs --tag networking` to see all
networking-related sections regardless of type.

Useful tag conventions:
- Feature area: `auth`, `networking`, `parsing`, `database`
- Stability: `stable`, `experimental`, `deprecated`
- Visibility: `public_api`, `internal`
- Priority: `critical`, `optional`

Keep tags lowercase and hyphen-free (use underscores).

## Using `visibility`

Mark sections as `private` when they are internal implementation details:

```rust
//#[parse_header_internal]
//# type: function
//# visibility: private
//# brief: Internal header parsing helper.
```

This is advisory — it doesn't affect compilation. But `mono validate` can use
it to warn when private sections are referenced from unrelated parts of the
codebase.

## Inline Annotations

Use `//# @tag: text` for sub-section markers that are searchable but don't
warrant their own section:

```rust
fn process(data: &[u8]) -> Result<Output, Error> {
    //# @perf: Hot path — avoid allocations here
    let mut buffer = Vec::with_capacity(data.len());

    //# @safety: Raw pointer access required for zero-copy parsing
    unsafe {
        // ...
    }

    //# @todo: Add support for streaming input
    Ok(Output::from(buffer))
}
```

Common annotation tags:
- `@todo` — Work to be done
- `@perf` — Performance-sensitive code
- `@safety` — Unsafe code justification
- `@hack` — Temporary workaround
- `@note` — Important context for future readers

## Compilation

Monobase files compile directly with standard toolchains:

```bash
rustc project.rs
```

The `//# ...` comments are invisible to the compiler. No preprocessing, no
build system wrapper, no intermediate files.

For projects that need dependencies (via Cargo), use a standard `Cargo.toml`
with `src/main.rs` as the monobase-annotated file. The Cargo build system
works normally.

## Workflow

The intended workflow is:

1. **Navigate with `mono toc` and `mono context`** to find and understand
   the code you need
2. **Edit with `mono edit`** to work on a focused section without scrolling
   through thousands of lines
3. **Validate with `mono validate`** to catch structural issues
4. **Compile normally** with your language's standard toolchain
