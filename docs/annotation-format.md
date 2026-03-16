# Annotation Format

Monobase annotations live in native language comments. They are invisible to
compilers and interpreters — your source files remain valid, compilable code.

Currently only Rust (`.rs`) files with the `//#` prefix are supported.

## File Header

Every monobase file starts with a header:

```rust
//# mono 0.1
//# name: my_project
//# lang: rust
//# description: Backend logic for the project.
```

- The first line **must** be `//# mono 0.1` (the version line).
- All other fields are optional.
- `lang` is inferred from the file extension if omitted.
- The header ends at the first line that isn't a `//# ...` comment.

## Section Markers

A section begins with a section header block and ends when the next section
begins (or at end of file).

```rust
//#[section_name]
//# type: function
//# tags: networking, http
//# uses: tcp_connect, parse_url
//# visibility: public
//# brief: Sends an HTTP GET request and returns the response body.

fn http_get(url: &str) -> Result<String, Error> {
    let parsed = parse_url(url)?;
    let stream = tcp_connect(&parsed.host, parsed.port)?;
    // ...
}
```

The opening marker `//#[name]` must be on its own line. Everything after the
metadata fields until the next section marker (or EOF) is the **body** — real,
compilable source code.

### Section Name Rules

- Declared in the opening marker: `//#[my_section]`
- Must be unique within the file
- Valid characters: `a-z`, `A-Z`, `0-9`, `_`

### Metadata Fields

| Field        | Required | Description |
|------------- |----------|-------------|
| `type`       | Yes      | Semantic role of the section (see types below) |
| `tags`       | No       | Comma-separated labels for filtering |
| `uses`       | No       | Comma-separated list of section names this section depends on |
| `visibility` | No       | `public` (default) or `private` |
| `brief`      | No       | One-line summary, shown in `mono toc` output |
| `asset`      | No       | Comma-separated paths to external files this section references |
| `lang`       | No       | Override language for this section's syntax highlighting |

### Section Types

| Type       | Use For |
|------------|---------|
| `module`   | Logical grouping with its own preamble (use declarations, etc) |
| `type`     | Struct, enum, trait, interface, class definition |
| `function` | Standalone function or method |
| `const`    | Constants, statics, configuration values |
| `macro`    | Macros, code generation templates |
| `test`     | Test functions and test helpers |
| `doc`      | Prose documentation, design notes (body is in comments) |
| `config`   | Build flags, feature toggles, imports |
| `raw`      | Anything that doesn't fit above |

Unrecognized types are treated as `raw` and produce a warning during validation.

## Dependencies (`uses`)

The `uses` field declares that a section references things defined in other
sections. These are logical dependencies:

```rust
//#[http_get]
//# type: function
//# uses: tcp_connect, parse_url

fn http_get(url: &str) -> Result<String, Error> {
    let parsed = parse_url(url)?;
    let stream = tcp_connect(&parsed.host, parsed.port)?;
    // ...
}
```

Dependencies are **not transitive** — if `A uses B` and `B uses C`, `A` does
not implicitly depend on `C`.

Cyclic dependencies are allowed but flagged by `mono validate`.

## Inline Annotations

Within a section body, you can place lightweight markers for sub-navigation:

```rust
//# @todo: Refactor this to use async
//# @safety: This block uses unsafe due to FFI boundary
//# @perf: Hot path — avoid allocations here
```

These don't create new sections. They're searchable metadata within a section.
The `@tag` can be any word — `todo`, `safety`, `perf`, `hack`, etc.

## Section Size

The `validate` command warns when a section body exceeds 200 lines (configurable
with `--max-section-lines`). This is a nudge toward granularity, not a hard
limit.
