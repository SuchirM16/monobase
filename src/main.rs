//# mono 0.1
//# name: mono
//# lang: rust
//# description: Monobase CLI tool — Phase 1 implementation.

//#[imports]
//# type: config
//# brief: Crate-level imports and use declarations.

use clap::{Parser, Subcommand, ValueEnum};
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::OnceLock;

//#[cli_types]
//# type: type
//# tags: cli
//# brief: Clap-derived CLI argument structs and enums.

#[derive(Parser, Debug)]
#[command(name = "mono", version, about = "Monobase CLI tool")]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Output format
    #[arg(long, default_value = "plain", global = true)]
    format: OutputFormat,
    /// Disable color output
    #[arg(long, global = true)]
    no_color: bool,
    /// Disable pager
    #[arg(long, global = true)]
    no_pager: bool,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print table of contents
    Toc {
        file: PathBuf,
        /// Filter by section type
        #[arg(long)]
        r#type: Option<String>,
        /// Filter by tag
        #[arg(long)]
        tag: Option<String>,
    },
    /// Show one or more sections
    Show {
        file: PathBuf,
        /// Comma-separated section names
        #[arg(long)]
        section: String,
    },
    /// Show section with dependency context
    Context {
        file: PathBuf,
        #[arg(long)]
        section: String,
        /// Depth: 0=body only, 1=dep signatures (default), 2=dep bodies
        #[arg(long, default_value = "1")]
        depth: u32,
        /// Expand specific function bodies (comma-separated)
        #[arg(long)]
        expand: Option<String>,
        /// Exclude specific dependencies (comma-separated)
        #[arg(long)]
        exclude: Option<String>,
    },
    /// Edit a section in $EDITOR
    Edit {
        file: PathBuf,
        #[arg(long)]
        section: String,
        /// Include read-only dependency context
        #[arg(long)]
        context: bool,
        /// Show what would change without writing
        #[arg(long)]
        dry_run: bool,
    },
    /// Search within section bodies
    Search {
        file: PathBuf,
        /// Search pattern
        pattern: String,
        /// Filter to specific section
        #[arg(long)]
        section: Option<String>,
        /// Use regex matching
        #[arg(long)]
        regex: bool,
    },
    /// Validate file structure and references
    Validate {
        file: PathBuf,
        /// Max section body size before warning
        #[arg(long, default_value = "200")]
        max_section_lines: usize,
    },
    /// Create a new monobase-annotated file
    Init {
        file: PathBuf,
        /// Project name
        #[arg(long)]
        name: Option<String>,
        /// Description
        #[arg(long)]
        description: Option<String>,
    },
}

#[derive(Debug, Clone, ValueEnum)]
enum OutputFormat {
    Plain,
    Json,
}

//#[data_model]
//# type: type
//# tags: core
//# brief: Core data structures for parsed monobase files.

#[derive(Debug, Clone, Serialize)]
struct MonoFile {
    path: PathBuf,
    header: FileHeader,
    sections: Vec<Section>,
    #[serde(skip)]
    raw_lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct FileHeader {
    version: String,
    name: Option<String>,
    lang: Option<String>,
    description: Option<String>,
    header_end_line: usize,
}

#[derive(Debug, Clone, Serialize)]
struct Section {
    name: String,
    section_type: SectionType,
    tags: Vec<String>,
    uses: Vec<String>,
    visibility: Visibility,
    brief: Option<String>,
    asset: Vec<String>,
    lang_override: Option<String>,
    inline_annotations: Vec<InlineAnnotation>,
    marker_line: usize,
    body_start_line: usize,
    body_end_line: usize,
}

impl Section {
    fn body_line_count(&self) -> usize {
        if self.body_end_line > self.body_start_line {
            self.body_end_line - self.body_start_line
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum SectionType {
    Module,
    Type,
    Function,
    Const,
    Macro,
    Test,
    Doc,
    Config,
    Raw,
}

impl SectionType {
    fn from_str_loose(s: &str) -> (Self, bool) {
        let is_known = true;
        match s.trim().to_lowercase().as_str() {
            "module" => (SectionType::Module, is_known),
            "type" => (SectionType::Type, is_known),
            "function" => (SectionType::Function, is_known),
            "const" => (SectionType::Const, is_known),
            "macro" => (SectionType::Macro, is_known),
            "test" => (SectionType::Test, is_known),
            "doc" => (SectionType::Doc, is_known),
            "config" => (SectionType::Config, is_known),
            "raw" => (SectionType::Raw, is_known),
            _ => (SectionType::Raw, false),
        }
    }

    fn as_str(&self) -> &'static str {
        match self {
            SectionType::Module => "module",
            SectionType::Type => "type",
            SectionType::Function => "function",
            SectionType::Const => "const",
            SectionType::Macro => "macro",
            SectionType::Test => "test",
            SectionType::Doc => "doc",
            SectionType::Config => "config",
            SectionType::Raw => "raw",
        }
    }
}

fn lang_from_extension(ext: &str) -> Option<&'static str> {
    match ext {
        "rs" => Some("rust"),
        "c" | "h" => Some("c"),
        "cpp" | "hpp" | "cc" | "cxx" => Some("cpp"),
        "go" => Some("go"),
        "java" => Some("java"),
        "js" => Some("javascript"),
        "ts" => Some("typescript"),
        "swift" => Some("swift"),
        "sv" | "svh" => Some("systemverilog"),
        "v" => Some("verilog"),
        "py" => Some("python"),
        "rb" => Some("ruby"),
        "sh" => Some("shell"),
        "html" => Some("html"),
        "xml" => Some("xml"),
        "sql" => Some("sql"),
        "lua" => Some("lua"),
        "hs" => Some("haskell"),
        "css" => Some("css"),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Visibility {
    Public,
    Private,
}

#[derive(Debug, Clone, Serialize)]
struct InlineAnnotation {
    tag: String,
    text: String,
    line: usize,
}

//#[function_model]
//# type: type
//# tags: indexer
//# uses: data_model
//# brief: Function index types for dependency analysis.

#[derive(Debug, Clone, Serialize)]
struct FunctionIndex {
    definitions: Vec<FunctionDef>,
    call_sites: Vec<CallSite>,
}

#[derive(Debug, Clone, Serialize)]
struct FunctionDef {
    name: String,
    full_signature: String,
    params: String,
    return_type: Option<String>,
    line: usize,
    section_name: String,
    is_method: bool,
    impl_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct CallSite {
    callee_name: String,
    line: usize,
    section_name: String,
    caller_function: Option<String>,
    is_method_call: bool,
}

//#[validation_types]
//# type: type
//# tags: validation
//# brief: Diagnostic types for validate command.

#[derive(Debug, Clone, Serialize)]
struct Diagnostic {
    level: DiagnosticLevel,
    message: String,
    section: Option<String>,
    line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum DiagnosticLevel {
    Error,
    Warning,
    Info,
}

//#[error_types]
//# type: type
//# tags: core
//# brief: MonoError enum with Display and Error impls.

#[derive(Debug)]
enum MonoError {
    NotAMonobaseFile(PathBuf),
    SectionNotFound { name: String, available: Vec<String> },
    Io(std::io::Error),
    Regex(regex::Error),
    EditConflict(String),
    EditAborted,
    FileAlreadyExists(PathBuf),
    InvalidArgument(String),
}

impl fmt::Display for MonoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MonoError::NotAMonobaseFile(p) => {
                write!(f, "not a monobase file: {}", p.display())
            }
            MonoError::SectionNotFound { name, available } => {
                write!(f, "section not found: \"{}\"", name)?;
                if !available.is_empty() {
                    let suggestion = find_closest(name, available);
                    if let Some(s) = suggestion {
                        write!(f, " (did you mean \"{}\"?)", s)?;
                    } else {
                        write!(f, " (available: {})", available.join(", "))?;
                    }
                }
                Ok(())
            }
            MonoError::Io(e) => write!(f, "{}", e),
            MonoError::Regex(e) => write!(f, "regex error: {}", e),
            MonoError::EditConflict(msg) => write!(f, "edit conflict: {}", msg),
            MonoError::EditAborted => write!(f, "edit aborted"),
            MonoError::FileAlreadyExists(p) => {
                write!(f, "file already exists: {}", p.display())
            }
            MonoError::InvalidArgument(msg) => write!(f, "invalid argument: {}", msg),
        }
    }
}

impl std::error::Error for MonoError {}

impl From<std::io::Error> for MonoError {
    fn from(e: std::io::Error) -> Self {
        MonoError::Io(e)
    }
}

impl From<regex::Error> for MonoError {
    fn from(e: regex::Error) -> Self {
        MonoError::Regex(e)
    }
}

fn find_closest(target: &str, candidates: &[String]) -> Option<String> {
    candidates
        .iter()
        .filter_map(|c| {
            let d = edit_distance(target, c);
            if d <= 3 {
                Some((d, c.clone()))
            } else {
                None
            }
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let m = a_bytes.len();
    let n = b_bytes.len();
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in 0..=m {
        dp[i][0] = i;
    }
    for j in 0..=n {
        dp[0][j] = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = if a_bytes[i - 1] == b_bytes[j - 1] {
                0
            } else {
                1
            };
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[m][n]
}

//#[regex_patterns]
//# type: const
//# tags: parser
//# brief: Compiled regex patterns for parsing and function indexing.

fn re_header_version() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^//#\s+mono\s+(\S+)\s*$").unwrap())
}

fn re_header_field() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^//#\s+(\w+):\s*(.+?)\s*$").unwrap())
}

fn re_section_marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^//#\[(\w+)\]\s*$").unwrap())
}

fn re_inline_annotation() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^//#\s+@(\w+):\s*(.+?)\s*$").unwrap())
}

fn re_mono_comment() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^//#").unwrap())
}

fn re_fn_def() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?x)
            ^[\ \t]*
            (pub(\([^)]*\))?\s+)?   # optional visibility
            (async\s+)?              # optional async
            fn\s+
            (\w+)                    # function name (capture 4)
            ([^(]*)?                 # optional generics
            \(([^)]*)\)              # parameters (capture 6)
            (?:\s*->\s*(.+?))?       # optional return type (capture 7)
            \s*[\{;]?\s*$
        ",
        )
        .unwrap()
    })
}

fn re_impl_block() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?x)
            ^[\ \t]*
            impl
            (?:<[^>]*>)?             # optional generics
            \s+
            (?:(\w+)\s+for\s+)?      # optional trait (capture 1)
            (\w+)                    # type name (capture 2)
        ",
        )
        .unwrap()
    })
}

fn re_call_site() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\w+)\s*\(").unwrap())
}

fn re_method_call() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\.(\w+)\s*\(").unwrap())
}

fn re_highlight_keywords() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\b(fn|let|mut|pub|use|mod|struct|enum|impl|trait|for|if|else|while|loop|match|return|self|Self|super|crate|async|await|where|type|const|static|unsafe|extern|ref|move|dyn|as|in|true|false|Ok|Err|Some|None)\b",
        )
        .unwrap()
    })
}

const RUST_KEYWORDS: &[&str] = &[
    "fn", "if", "else", "while", "for", "loop", "match", "return", "let", "as", "mut", "ref",
    "unsafe", "struct", "enum", "trait", "impl", "type", "where", "use", "mod", "pub", "crate",
    "self", "super", "Self", "break", "continue", "move", "async", "await", "dyn", "true",
    "false", "in", "extern", "const", "static",
];

const RUST_COMMON_MACROS: &[&str] = &[
    "println", "eprintln", "format", "vec", "assert", "assert_eq", "assert_ne", "panic", "todo",
    "unimplemented", "dbg", "cfg", "derive", "include", "write", "writeln", "matches",
];

const RUST_COMMON_METHODS: &[&str] = &[
    "clone", "unwrap", "expect", "map", "filter", "collect", "iter", "into", "as_ref",
    "to_string", "to_lowercase", "to_uppercase", "len", "is_empty", "push", "pop", "insert",
    "remove", "contains", "get", "lines", "trim", "split", "join", "starts_with", "ends_with",
    "chars", "bytes", "display", "ok", "err", "and_then", "or_else", "unwrap_or",
    "unwrap_or_else", "unwrap_or_default", "is_some", "is_none", "is_ok", "is_err", "as_str",
    "to_owned", "into_iter", "enumerate", "zip", "take", "skip", "flat_map", "any", "all",
    "find", "position", "count", "sum", "min", "max", "sort", "sort_by", "sort_by_key",
    "reverse", "dedup", "retain", "extend", "drain", "clear", "entry", "or_insert",
    "or_insert_with", "and_modify", "key", "value", "values", "keys", "parse", "replace",
    "replace_all", "captures", "is_match", "find", "write_all", "flush",
];

//#[parser]
//# type: function
//# tags: core, parser
//# uses: data_model, regex_patterns
//# brief: Parse a source file into a MonoFile.

fn parse_file(path: &Path) -> Result<MonoFile, MonoError> {
    let content = fs::read_to_string(path)?;
    parse_content(path, &content)
}

fn parse_content(path: &Path, content: &str) -> Result<MonoFile, MonoError> {
    let raw_lines: Vec<String> = content.lines().map(String::from).collect();

    let re_ver = re_header_version();
    let re_field = re_header_field();
    let re_sec = re_section_marker();
    let re_annot = re_inline_annotation();
    let re_mono = re_mono_comment();

    // Parse header
    let mut version = String::new();
    let mut h_name = None;
    let mut h_lang = None;
    let mut h_desc = None;
    let mut header_end = 0;
    let mut found_header = false;

    for (i, line) in raw_lines.iter().enumerate() {
        if let Some(caps) = re_ver.captures(line) {
            version = caps[1].to_string();
            found_header = true;
            continue;
        }
        if found_header && re_mono.is_match(line) {
            if let Some(caps) = re_field.captures(line) {
                let key = &caps[1];
                let val = caps[2].to_string();
                match key {
                    "name" => h_name = Some(val),
                    "lang" => h_lang = Some(val),
                    "description" => h_desc = Some(val),
                    _ => {}
                }
                continue;
            }
        }
        // If we had a header and hit a non-mono line, or if we hit a section marker
        if found_header {
            header_end = i;
            break;
        }
        // If first non-blank, non-comment line and no header found
        if !line.trim().is_empty() && !found_header {
            return Err(MonoError::NotAMonobaseFile(path.to_path_buf()));
        }
    }

    if !found_header {
        return Err(MonoError::NotAMonobaseFile(path.to_path_buf()));
    }

    let header = FileHeader {
        version,
        name: h_name,
        lang: h_lang,
        description: h_desc,
        header_end_line: header_end,
    };

    // Parse sections
    let mut sections: Vec<Section> = Vec::new();
    let mut current_section: Option<SectionBuilder> = None;

    for (i, line) in raw_lines.iter().enumerate() {
        if i < header_end {
            continue;
        }

        if let Some(caps) = re_sec.captures(line) {
            // Finalize previous section
            if let Some(builder) = current_section.take() {
                sections.push(builder.finalize(i));
            }
            current_section = Some(SectionBuilder::new(caps[1].to_string(), i));
            continue;
        }

        if let Some(ref mut builder) = current_section {
            if builder.in_header {
                if let Some(caps) = re_field.captures(line) {
                    let key = &caps[1];
                    let val = caps[2].to_string();
                    builder.set_field(key, val);
                    continue;
                }
                // Check for empty/blank mono comment lines in header
                if re_mono.is_match(line) && re_field.captures(line).is_none() {
                    // Could be a blank mono comment line, skip
                    continue;
                }
                // Non-mono line: header is done, body starts
                builder.in_header = false;
                builder.body_start_line = i;
            }

            // In body: check for inline annotations
            if !builder.in_header {
                if let Some(caps) = re_annot.captures(line) {
                    builder.annotations.push(InlineAnnotation {
                        tag: caps[1].to_string(),
                        text: caps[2].to_string(),
                        line: i,
                    });
                }
            }
        }
    }

    // Finalize last section
    if let Some(builder) = current_section.take() {
        sections.push(builder.finalize(raw_lines.len()));
    }

    Ok(MonoFile {
        path: path.to_path_buf(),
        header,
        sections,
        raw_lines,
    })
}

struct SectionBuilder {
    name: String,
    marker_line: usize,
    section_type: Option<SectionType>,
    type_is_known: bool,
    tags: Vec<String>,
    uses: Vec<String>,
    visibility: Visibility,
    brief: Option<String>,
    asset: Vec<String>,
    lang_override: Option<String>,
    annotations: Vec<InlineAnnotation>,
    in_header: bool,
    body_start_line: usize,
}

impl SectionBuilder {
    fn new(name: String, marker_line: usize) -> Self {
        SectionBuilder {
            name,
            marker_line,
            section_type: None,
            type_is_known: true,
            tags: Vec::new(),
            uses: Vec::new(),
            visibility: Visibility::Public,
            brief: None,
            asset: Vec::new(),
            lang_override: None,
            annotations: Vec::new(),
            in_header: true,
            body_start_line: marker_line + 1,
        }
    }

    fn set_field(&mut self, key: &str, value: String) {
        match key {
            "type" => {
                let (st, known) = SectionType::from_str_loose(&value);
                self.section_type = Some(st);
                self.type_is_known = known;
            }
            "tags" => {
                self.tags = value.split(',').map(|s| s.trim().to_string()).collect();
            }
            "uses" => {
                self.uses = value.split(',').map(|s| s.trim().to_string()).collect();
            }
            "visibility" => {
                self.visibility = if value.trim().to_lowercase() == "private" {
                    Visibility::Private
                } else {
                    Visibility::Public
                };
            }
            "brief" => self.brief = Some(value),
            "asset" => {
                self.asset = value.split(',').map(|s| s.trim().to_string()).collect();
            }
            "lang" => self.lang_override = Some(value),
            _ => {}
        }
    }

    fn finalize(self, next_section_line: usize) -> Section {
        Section {
            name: self.name,
            section_type: self.section_type.unwrap_or(SectionType::Raw),
            tags: self.tags,
            uses: self.uses,
            visibility: self.visibility,
            brief: self.brief,
            asset: self.asset,
            lang_override: self.lang_override,
            inline_annotations: self.annotations,
            marker_line: self.marker_line,
            body_start_line: self.body_start_line,
            body_end_line: next_section_line,
        }
    }
}

//#[function_indexer]
//# type: function
//# tags: indexer
//# uses: function_model, regex_patterns, data_model
//# brief: Extract function definitions and call sites from section bodies.

fn build_function_index(mono_file: &MonoFile) -> FunctionIndex {
    let re_fn = re_fn_def();
    let re_impl = re_impl_block();
    let re_call = re_call_site();
    let re_method = re_method_call();

    let mut definitions = Vec::new();
    let mut call_sites = Vec::new();

    let keyword_set: HashSet<&str> = RUST_KEYWORDS.iter().copied().collect();
    let macro_set: HashSet<&str> = RUST_COMMON_MACROS.iter().copied().collect();
    let method_set: HashSet<&str> = RUST_COMMON_METHODS.iter().copied().collect();

    for section in &mono_file.sections {
        let mut current_impl_type: Option<String> = None;
        let mut impl_brace_depth: Option<usize> = None;
        let mut brace_depth: usize = 0;
        let mut current_fn: Option<String> = None;
        let mut fn_brace_depth: Option<usize> = None;

        for line_idx in section.body_start_line..section.body_end_line {
            let line = &mono_file.raw_lines[line_idx];
            let trimmed = line.trim();

            // Skip comments and monobase annotations
            if trimmed.starts_with("//") || trimmed.starts_with("//#") {
                continue;
            }

            // Detect impl blocks
            if let Some(caps) = re_impl.captures(line) {
                let type_name = caps.get(2).map(|m| m.as_str().to_string())
                    .unwrap_or_default();
                current_impl_type = Some(type_name);
                impl_brace_depth = Some(brace_depth);
            }

            // Detect function definitions
            if let Some(caps) = re_fn.captures(line) {
                let fn_name = caps[4].to_string();
                let vis_part = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let async_part = caps.get(3).map(|m| m.as_str()).unwrap_or("");
                let generics = caps.get(5).map(|m| m.as_str().trim()).unwrap_or("");
                let params = caps.get(6).map(|m| m.as_str()).unwrap_or("");
                let ret = caps.get(7).map(|m| m.as_str().trim().to_string());

                let sig = format!(
                    "{}{}fn {}{}({}){}",
                    vis_part,
                    async_part,
                    fn_name,
                    generics,
                    params,
                    ret.as_ref()
                        .map(|r| format!(" -> {}", r))
                        .unwrap_or_default()
                );

                definitions.push(FunctionDef {
                    name: fn_name.clone(),
                    full_signature: sig.trim().to_string(),
                    params: params.to_string(),
                    return_type: ret,
                    line: line_idx,
                    section_name: section.name.clone(),
                    is_method: current_impl_type.is_some(),
                    impl_type: current_impl_type.clone(),
                });

                current_fn = Some(fn_name);
                fn_brace_depth = Some(brace_depth);
            }

            // Update brace depth
            for ch in line.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => {
                        if brace_depth > 0 {
                            brace_depth -= 1;
                        }
                        // Check if fn scope ended
                        if let Some(fd) = fn_brace_depth {
                            if brace_depth == fd {
                                current_fn = None;
                                fn_brace_depth = None;
                            }
                        }
                        // Check if impl scope ended
                        if let Some(id) = impl_brace_depth {
                            if brace_depth == id {
                                current_impl_type = None;
                                impl_brace_depth = None;
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Detect call sites (skip fn definition lines themselves)
            if re_fn.is_match(line) || re_impl.is_match(line) {
                continue;
            }

            // Function calls
            for caps in re_call.captures_iter(line) {
                let callee = &caps[1];
                if !keyword_set.contains(callee) && !macro_set.contains(callee) {
                    call_sites.push(CallSite {
                        callee_name: callee.to_string(),
                        line: line_idx,
                        section_name: section.name.clone(),
                        caller_function: current_fn.clone(),
                        is_method_call: false,
                    });
                }
            }

            // Method calls
            for caps in re_method.captures_iter(line) {
                let callee = &caps[1];
                if !method_set.contains(callee) && !keyword_set.contains(callee) {
                    call_sites.push(CallSite {
                        callee_name: callee.to_string(),
                        line: line_idx,
                        section_name: section.name.clone(),
                        caller_function: current_fn.clone(),
                        is_method_call: true,
                    });
                }
            }
        }
    }

    FunctionIndex {
        definitions,
        call_sites,
    }
}

fn build_fn_to_section_map(index: &FunctionIndex) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for def in &index.definitions {
        map.insert(def.name.clone(), def.section_name.clone());
    }
    map
}

fn get_fn_def<'a>(index: &'a FunctionIndex, name: &str) -> Option<&'a FunctionDef> {
    index.definitions.iter().find(|d| d.name == name)
}

//#[output_helpers]
//# type: function
//# tags: display
//# uses: cli_types
//# brief: ANSI color helpers, table formatting, pager integration.

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const BLUE: &str = "\x1b[34m";
const CYAN: &str = "\x1b[36m";

fn use_color(cli: &Cli) -> bool {
    if cli.no_color || matches!(cli.format, OutputFormat::Json) {
        return false;
    }
    if std::env::var("NO_COLOR").is_ok() {
        return false;
    }
    atty_stdout()
}

fn atty_stdout() -> bool {
    unsafe {
        libc_isatty(1) != 0
    }
}

// Minimal isatty without libc crate
extern "C" {
    #[link_name = "isatty"]
    fn libc_isatty(fd: i32) -> i32;
}

fn highlight_rust_line(line: &str, color: bool) -> String {
    if !color {
        return line.to_string();
    }

    // Highlight comments first (everything after //)
    if let Some(idx) = find_comment_start(line) {
        let code_part = &line[..idx];
        let comment_part = &line[idx..];
        let highlighted_code = re_highlight_keywords()
            .replace_all(code_part, |caps: &regex::Captures| {
                format!("{}{}{}{}", BLUE, BOLD, &caps[1], RESET)
            });
        return format!("{}{}{}{}", highlighted_code, GREEN, comment_part, RESET);
    }

    // Highlight keywords
    re_highlight_keywords()
        .replace_all(line, |caps: &regex::Captures| {
            format!("{}{}{}{}", BLUE, BOLD, &caps[1], RESET)
        })
        .to_string()
}

fn find_comment_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_string = !in_string;
        }
        if !in_string && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn output_with_pager(content: &str, cli: &Cli) {
    if matches!(cli.format, OutputFormat::Json) || cli.no_pager {
        print!("{}", content);
        return;
    }

    if !atty_stdout() {
        print!("{}", content);
        return;
    }

    let pager_cmd = std::env::var("PAGER").unwrap_or_else(|_| "less -RF".to_string());
    let parts: Vec<&str> = pager_cmd.split_whitespace().collect();
    if parts.is_empty() {
        print!("{}", content);
        return;
    }

    let mut child = match process::Command::new(parts[0])
        .args(&parts[1..])
        .stdin(process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => {
            print!("{}", content);
            return;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(content.as_bytes());
    }
    let _ = child.wait();
}

fn section_header_line(name: &str, stype: &SectionType, file: &Path, start: usize, end: usize, color: bool) -> String {
    let (b, r) = if color { (BOLD, RESET) } else { ("", "") };
    format!(
        "{}── {} ({}) ── {}:{}-{} ──{}",
        b,
        name,
        stype.as_str(),
        file.file_name().unwrap_or_default().to_string_lossy(),
        start + 1,
        end,
        r
    )
}

fn format_line_gutter(line_num: usize, color: bool) -> String {
    let (d, r) = if color { (DIM, RESET) } else { ("", "") };
    format!("{}{:>5} │{} ", d, line_num + 1, r)
}

//#[cmd_toc]
//# type: function
//# tags: command
//# uses: data_model, output_helpers, parser
//# brief: Implementation of the `toc` command.

fn cmd_toc(
    file: &Path,
    type_filter: Option<&str>,
    tag_filter: Option<&str>,
    cli: &Cli,
) -> Result<(), MonoError> {
    let mono = parse_file(file)?;

    let mut sections: Vec<&Section> = mono.sections.iter().collect();

    if let Some(tf) = type_filter {
        let (target_type, _) = SectionType::from_str_loose(tf);
        sections.retain(|s| s.section_type == target_type);
    }

    if let Some(tag) = tag_filter {
        sections.retain(|s| s.tags.iter().any(|t| t == tag));
    }

    if matches!(cli.format, OutputFormat::Json) {
        let json_sections: Vec<serde_json::Value> = sections
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name,
                    "type": s.section_type.as_str(),
                    "tags": s.tags,
                    "uses": s.uses,
                    "visibility": s.visibility,
                    "brief": s.brief,
                    "line": s.marker_line + 1,
                    "body_lines": s.body_line_count(),
                })
            })
            .collect();
        let output = serde_json::json!({
            "file": file.file_name().unwrap_or_default().to_string_lossy(),
            "sections": json_sections,
        });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return Ok(());
    }

    if sections.is_empty() {
        println!("(no sections found)");
        return Ok(());
    }

    let color = use_color(cli);
    let (b, r) = if color { (BOLD, RESET) } else { ("", "") };

    // Calculate column widths
    let name_width = sections.iter().map(|s| s.name.len()).max().unwrap_or(7).max(7);
    let type_width = sections
        .iter()
        .map(|s| s.section_type.as_str().len())
        .max()
        .unwrap_or(4)
        .max(4);

    let mut output = String::new();
    output.push_str(&format!(
        "  {b}{:<name_w$}   {:<type_w$}   Brief{r}\n",
        "Section",
        "Type",
        name_w = name_width,
        type_w = type_width,
        b = b,
        r = r,
    ));
    output.push_str(&format!(
        "  {:<name_w$}   {:<type_w$}   ─────\n",
        "───────",
        "────",
        name_w = name_width,
        type_w = type_width,
    ));

    for s in &sections {
        let brief = s.brief.as_deref().unwrap_or("");
        output.push_str(&format!(
            "  {:<name_w$}   {:<type_w$}   {}\n",
            s.name,
            s.section_type.as_str(),
            brief,
            name_w = name_width,
            type_w = type_width,
        ));
    }

    output_with_pager(&output, cli);
    Ok(())
}

//#[cmd_show]
//# type: function
//# tags: command
//# uses: data_model, output_helpers, parser
//# brief: Implementation of the `show` command.

fn cmd_show(file: &Path, section_names: &str, cli: &Cli) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    let names: Vec<&str> = section_names.split(',').map(|s| s.trim()).collect();
    let color = use_color(cli);

    let available: Vec<String> = mono.sections.iter().map(|s| s.name.clone()).collect();

    if matches!(cli.format, OutputFormat::Json) {
        let mut json_sections = Vec::new();
        for name in &names {
            let section = mono
                .sections
                .iter()
                .find(|s| s.name == *name)
                .ok_or_else(|| MonoError::SectionNotFound {
                    name: name.to_string(),
                    available: available.clone(),
                })?;
            let body: String = mono.raw_lines[section.body_start_line..section.body_end_line]
                .join("\n");
            json_sections.push(serde_json::json!({
                "name": section.name,
                "type": section.section_type.as_str(),
                "file": file.file_name().unwrap_or_default().to_string_lossy(),
                "start_line": section.body_start_line + 1,
                "end_line": section.body_end_line,
                "body": body,
                "tags": section.tags,
                "uses": section.uses,
                "brief": section.brief,
            }));
        }
        let output = serde_json::json!({ "sections": json_sections });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return Ok(());
    }

    let mut output = String::new();
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            output.push('\n');
        }
        let section = mono
            .sections
            .iter()
            .find(|s| s.name == *name)
            .ok_or_else(|| MonoError::SectionNotFound {
                name: name.to_string(),
                available: available.clone(),
            })?;
        output.push_str(&section_header_line(
            &section.name,
            &section.section_type,
            file,
            section.body_start_line,
            section.body_end_line,
            color,
        ));
        output.push('\n');
        for line_idx in section.body_start_line..section.body_end_line {
            let line = &mono.raw_lines[line_idx];
            output.push_str(&format_line_gutter(line_idx, color));
            output.push_str(&highlight_rust_line(line, color));
            output.push('\n');
        }
    }

    output_with_pager(&output, cli);
    Ok(())
}

//#[cmd_context]
//# type: function
//# tags: command
//# uses: data_model, function_model, function_indexer, output_helpers, parser
//# brief: Implementation of the `context` command with depth/expand/exclude.

fn cmd_context(
    file: &Path,
    section_name: &str,
    depth: u32,
    expand: Option<&str>,
    exclude: Option<&str>,
    cli: &Cli,
) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    let available: Vec<String> = mono.sections.iter().map(|s| s.name.clone()).collect();

    let section = mono
        .sections
        .iter()
        .find(|s| s.name == section_name)
        .ok_or_else(|| MonoError::SectionNotFound {
            name: section_name.to_string(),
            available: available.clone(),
        })?;

    let index = build_function_index(&mono);
    let fn_to_section = build_fn_to_section_map(&index);

    let expand_set: HashSet<&str> = expand
        .map(|e| e.split(',').map(|s| s.trim()).collect())
        .unwrap_or_default();
    let exclude_set: HashSet<&str> = exclude
        .map(|e| e.split(',').map(|s| s.trim()).collect())
        .unwrap_or_default();

    // Collect resolved call sites in this section
    let section_calls: Vec<&CallSite> = index
        .call_sites
        .iter()
        .filter(|cs| cs.section_name == section_name)
        .filter(|cs| !exclude_set.contains(cs.callee_name.as_str()))
        .collect();

    // Build line -> call annotations map
    let mut line_annotations: HashMap<usize, Vec<String>> = HashMap::new();
    for cs in &section_calls {
        if let Some(target_section) = fn_to_section.get(&cs.callee_name) {
            line_annotations
                .entry(cs.line)
                .or_default()
                .push(format!("{} [section: {}]", cs.callee_name, target_section));
        }
    }

    // Collect unique dependencies
    let mut dep_names: Vec<String> = Vec::new();
    let mut seen_deps: HashSet<String> = HashSet::new();
    for cs in &section_calls {
        if fn_to_section.contains_key(&cs.callee_name) && seen_deps.insert(cs.callee_name.clone())
        {
            dep_names.push(cs.callee_name.clone());
        }
    }

    let color = use_color(cli);

    if matches!(cli.format, OutputFormat::Json) {
        let call_annotations: Vec<serde_json::Value> = section_calls
            .iter()
            .filter_map(|cs| {
                fn_to_section.get(&cs.callee_name).map(|target| {
                    serde_json::json!({
                        "line": cs.line + 1,
                        "callee": cs.callee_name,
                        "target_section": target,
                    })
                })
            })
            .collect();

        let dependencies: Vec<serde_json::Value> = dep_names
            .iter()
            .filter_map(|name| {
                get_fn_def(&index, name).map(|def| {
                    let body = if depth >= 2 || expand_set.contains(name.as_str()) {
                        let sec = mono.sections.iter().find(|s| s.name == def.section_name);
                        sec.map(|s| {
                            mono.raw_lines[s.body_start_line..s.body_end_line].join("\n")
                        })
                    } else {
                        None
                    };
                    serde_json::json!({
                        "function": def.name,
                        "section": def.section_name,
                        "signature": def.full_signature,
                        "body": body,
                    })
                })
            })
            .collect();

        let body = mono.raw_lines[section.body_start_line..section.body_end_line].join("\n");
        let output = serde_json::json!({
            "section": {
                "name": section.name,
                "type": section.section_type.as_str(),
                "file": file.file_name().unwrap_or_default().to_string_lossy(),
                "start_line": section.body_start_line + 1,
                "end_line": section.body_end_line,
                "body": body,
                "call_annotations": call_annotations,
            },
            "dependencies": dependencies,
        });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return Ok(());
    }

    // Plain output
    let mut output = String::new();

    // Section header
    output.push_str(&section_header_line(
        &section.name,
        &section.section_type,
        file,
        section.body_start_line,
        section.body_end_line,
        color,
    ));
    output.push('\n');
    output.push('\n');

    // Section body with call-site annotations
    let (dim_start, dim_end) = if color { (DIM, RESET) } else { ("", "") };
    for line_idx in section.body_start_line..section.body_end_line {
        let line = &mono.raw_lines[line_idx];
        let highlighted = highlight_rust_line(line, color);
        if let Some(annotations) = line_annotations.get(&line_idx) {
            let annot_str = annotations
                .iter()
                .map(|a| format!("→ {}", a))
                .collect::<Vec<_>>()
                .join(", ");
            output.push_str(&format!(
                "{}  {}// {}{}\n",
                highlighted, dim_start, annot_str, dim_end
            ));
        } else {
            output.push_str(&highlighted);
            output.push('\n');
        }
    }

    // Dependencies section
    if depth > 0 && !dep_names.is_empty() {
        let (b, r) = if color { (BOLD, RESET) } else { ("", "") };
        output.push_str(&format!("\n{}── Dependencies ──{}\n\n", b, r));

        for dep_name in &dep_names {
            if let Some(def) = get_fn_def(&index, dep_name) {
                let target_section = &def.section_name;
                if depth >= 2 || expand_set.contains(dep_name.as_str()) {
                    // Show full body
                    output.push_str(&format!(
                        "  ▶ {}  [{}]\n",
                        dep_name, target_section
                    ));
                    if let Some(sec) = mono.sections.iter().find(|s| s.name == *target_section) {
                        for line_idx in sec.body_start_line..sec.body_end_line {
                            output.push_str(&format!(
                                "    {}\n",
                                highlight_rust_line(&mono.raw_lines[line_idx], color)
                            ));
                        }
                        output.push('\n');
                    }
                } else {
                    // Show signature only
                    let sig_display = if color {
                        highlight_rust_line(&def.full_signature, color)
                    } else {
                        def.full_signature.clone()
                    };
                    output.push_str(&format!(
                        "  ▶ {:<20} [{:<20}] {}\n",
                        dep_name, target_section, sig_display
                    ));
                }
            }
        }
    } else if depth > 0 {
        let (d, r) = if color { (DIM, RESET) } else { ("", "") };
        output.push_str(&format!("\n{}No dependencies detected.{}\n", d, r));
    }

    output_with_pager(&output, cli);
    Ok(())
}

//#[cmd_edit]
//# type: function
//# tags: command
//# uses: data_model, function_model, function_indexer, output_helpers, parser
//# brief: Implementation of the `edit` command with atomic write-back.

fn cmd_edit(
    file: &Path,
    section_names_str: &str,
    with_context: bool,
    dry_run: bool,
    cli: &Cli,
) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    let available: Vec<String> = mono.sections.iter().map(|s| s.name.clone()).collect();
    let names: Vec<&str> = section_names_str.split(',').map(|s| s.trim()).collect();

    // Validate all section names exist
    let mut target_sections: Vec<&Section> = Vec::new();
    for name in &names {
        let section = mono
            .sections
            .iter()
            .find(|s| s.name == *name)
            .ok_or_else(|| MonoError::SectionNotFound {
                name: name.to_string(),
                available: available.clone(),
            })?;
        target_sections.push(section);
    }

    // Record source file state for conflict detection
    let original_bytes = fs::read(file)?;
    let original_hash = simple_hash(&original_bytes);
    let original_mtime = fs::metadata(file)?.modified()?;

    // Build temp file content
    let mut temp_content = String::new();

    if with_context {
        let index = build_function_index(&mono);
        let fn_to_section = build_fn_to_section_map(&index);

        temp_content.push_str("// ── mono:reference (read-only) ──────────────────────────────\n");

        // Collect dependencies for all target sections
        let mut seen = HashSet::new();
        for section in &target_sections {
            let section_calls: Vec<&CallSite> = index
                .call_sites
                .iter()
                .filter(|cs| cs.section_name == section.name)
                .collect();

            for cs in section_calls {
                if let Some(target) = fn_to_section.get(&cs.callee_name) {
                    if target != &section.name && seen.insert(cs.callee_name.clone()) {
                        if let Some(def) = get_fn_def(&index, &cs.callee_name) {
                            temp_content.push_str(&format!(
                                "// From section: {}\n// {}\n//\n",
                                target, def.full_signature
                            ));
                        }
                    }
                }
            }
        }
        temp_content.push_str("// ── mono:edit ───────────────────────────────────────────────\n\n");
    }

    if names.len() == 1 {
        let section = target_sections[0];
        for line_idx in section.body_start_line..section.body_end_line {
            temp_content.push_str(&mono.raw_lines[line_idx]);
            temp_content.push('\n');
        }
    } else {
        for section in &target_sections {
            temp_content.push_str(&format!(
                "// ── mono:section {} ───────────────────────────────────\n\n",
                section.name
            ));
            for line_idx in section.body_start_line..section.body_end_line {
                temp_content.push_str(&mono.raw_lines[line_idx]);
                temp_content.push('\n');
            }
            temp_content.push('\n');
        }
    }

    // Create temp file with matching extension for editor syntax highlighting
    let file_ext = file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("rs");
    let name_part = names.join("_");
    let temp = tempfile::Builder::new()
        .prefix(&format!("mono_edit_{}_", name_part))
        .suffix(&format!(".{}", file_ext))
        .tempfile()?;

    let temp_path = temp.path().to_path_buf();
    fs::write(&temp_path, &temp_content)?;

    if dry_run {
        // For dry-run, just show what would be the temp file content
        if matches!(cli.format, OutputFormat::Json) {
            let output = serde_json::json!({
                "dry_run": true,
                "temp_file_content": temp_content,
                "sections": names,
            });
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
        } else {
            println!("Dry run — temp file would contain:\n");
            println!("{}", temp_content);
        }
        return Ok(());
    }

    // Open editor
    let editor = std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_string());

    let parts: Vec<&str> = editor.split_whitespace().collect();
    let status = process::Command::new(parts[0])
        .args(&parts[1..])
        .arg(&temp_path)
        .status()?;

    if !status.success() {
        return Err(MonoError::EditAborted);
    }

    // Read back edited content
    let edited_content = fs::read_to_string(&temp_path)?;

    // Check if content actually changed
    if edited_content == temp_content {
        eprintln!("No changes made.");
        return Ok(());
    }

    // Conflict detection
    let current_bytes = fs::read(file)?;
    let current_hash = simple_hash(&current_bytes);
    let current_mtime = fs::metadata(file)?.modified()?;

    if current_mtime != original_mtime && current_hash != original_hash {
        eprintln!(
            "warning: source file was modified externally. Edited content preserved at: {}",
            temp_path.display()
        );
        // Keep the temp file alive by persisting it
        let _ = temp.keep();
        return Err(MonoError::EditConflict(
            "source file modified while editing".to_string(),
        ));
    }

    // Parse back edited sections
    let edited_sections = parse_edited_content(&edited_content, &names, with_context)?;

    // Build new file content
    let mut new_lines: Vec<String> = Vec::new();
    let mut line_idx = 0;

    // Sort target sections by body_start_line
    let mut sorted: Vec<&&Section> = target_sections.iter().collect();
    sorted.sort_by_key(|s| s.body_start_line);

    for section in &sorted {
        // Copy lines before this section's body
        while line_idx < section.body_start_line {
            new_lines.push(mono.raw_lines[line_idx].clone());
            line_idx += 1;
        }
        // Insert edited body
        if let Some(edited) = edited_sections.get(&section.name) {
            for edited_line in edited {
                new_lines.push(edited_line.clone());
            }
        }
        // Skip original body lines
        line_idx = section.body_end_line;
    }
    // Copy remaining lines
    while line_idx < mono.raw_lines.len() {
        new_lines.push(mono.raw_lines[line_idx].clone());
        line_idx += 1;
    }

    // Atomic write-back
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut write_temp = tempfile::NamedTempFile::new_in(dir)?;
    for (i, line) in new_lines.iter().enumerate() {
        if i < new_lines.len() - 1 {
            writeln!(write_temp, "{}", line)?;
        } else {
            // Last line: only add newline if original file ended with one
            let original_ended_with_newline = original_bytes.last() == Some(&b'\n');
            if original_ended_with_newline {
                writeln!(write_temp, "{}", line)?;
            } else {
                write!(write_temp, "{}", line)?;
            }
        }
    }
    write_temp.persist(file).map_err(|e| MonoError::Io(e.error))?;

    let section_count = names.len();
    eprintln!(
        "Written changes to {} section{} in {}",
        section_count,
        if section_count == 1 { "" } else { "s" },
        file.display()
    );

    Ok(())
}

fn parse_edited_content(
    content: &str,
    section_names: &[&str],
    had_context: bool,
) -> Result<HashMap<String, Vec<String>>, MonoError> {
    let lines: Vec<&str> = content.lines().collect();
    let mut result = HashMap::new();

    let start_idx = if had_context {
        let edit_marker = lines
            .iter()
            .position(|l| l.contains("mono:edit"))
            .ok_or_else(|| {
                MonoError::InvalidArgument("missing mono:edit marker in edited file".to_string())
            })?;
        // Skip the marker line and any immediately following blank line
        let mut idx = edit_marker + 1;
        if idx < lines.len() && lines[idx].is_empty() {
            idx += 1;
        }
        idx
    } else {
        0
    };

    if section_names.len() == 1 {
        let body: Vec<String> = lines[start_idx..].iter().map(|s| s.to_string()).collect();
        result.insert(section_names[0].to_string(), body);
        return Ok(result);
    }

    // Multiple sections: split on markers
    let mut current_section: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();

    for line in &lines[start_idx..] {
        if let Some(name) = parse_section_edit_marker(line) {
            if let Some(prev_name) = current_section.take() {
                trim_trailing_blanks(&mut current_lines);
                result.insert(prev_name, current_lines);
                current_lines = Vec::new();
            }
            current_section = Some(name);
            continue;
        }
        if current_section.is_some() {
            current_lines.push(line.to_string());
        }
    }
    if let Some(name) = current_section {
        trim_trailing_blanks(&mut current_lines);
        result.insert(name, current_lines);
    }

    // Validate all sections present
    for name in section_names {
        if !result.contains_key(*name) {
            return Err(MonoError::InvalidArgument(format!(
                "section marker for \"{}\" not found in edited content",
                name
            )));
        }
    }

    Ok(result)
}

fn parse_section_edit_marker(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.starts_with("// ── mono:section ") {
        let rest = trimmed.strip_prefix("// ── mono:section ")?;
        let name = rest.trim_end_matches('─').trim_end().trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
}

fn trim_trailing_blanks(lines: &mut Vec<String>) {
    while lines.last().map_or(false, |l| l.is_empty()) {
        lines.pop();
    }
}

fn simple_hash(data: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

//#[cmd_search]
//# type: function
//# tags: command
//# uses: data_model, output_helpers, parser
//# brief: Implementation of the `search` command.

fn cmd_search(
    file: &Path,
    pattern: &str,
    section_filter: Option<&str>,
    use_regex: bool,
    cli: &Cli,
) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    let color = use_color(cli);

    let re = if use_regex {
        Some(Regex::new(pattern)?)
    } else {
        None
    };

    let sections: Vec<&Section> = if let Some(name) = section_filter {
        let available: Vec<String> = mono.sections.iter().map(|s| s.name.clone()).collect();
        let s = mono
            .sections
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| MonoError::SectionNotFound {
                name: name.to_string(),
                available,
            })?;
        vec![s]
    } else {
        mono.sections.iter().collect()
    };

    #[derive(Serialize)]
    struct SearchMatch {
        line: usize,
        text: String,
    }

    #[derive(Serialize)]
    struct SectionResult {
        section: String,
        matches: Vec<SearchMatch>,
    }

    let mut results: Vec<SectionResult> = Vec::new();
    let mut total_matches = 0;

    for section in &sections {
        let mut section_matches = Vec::new();
        for line_idx in section.body_start_line..section.body_end_line {
            let line = &mono.raw_lines[line_idx];
            let matched = if let Some(ref re) = re {
                re.is_match(line)
            } else {
                line.contains(pattern)
            };
            if matched {
                section_matches.push(SearchMatch {
                    line: line_idx + 1,
                    text: line.clone(),
                });
                total_matches += 1;
            }
        }
        if !section_matches.is_empty() {
            results.push(SectionResult {
                section: section.name.clone(),
                matches: section_matches,
            });
        }
    }

    if matches!(cli.format, OutputFormat::Json) {
        let output = serde_json::json!({
            "results": results,
            "total_matches": total_matches,
        });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return Ok(());
    }

    if results.is_empty() {
        println!("No matches found.");
        return Ok(());
    }

    let mut output = String::new();
    let (b, r) = if color { (BOLD, RESET) } else { ("", "") };
    let (y, yr) = if color {
        (format!("{}{}", YELLOW, BOLD), RESET.to_string())
    } else {
        (String::new(), String::new())
    };

    for result in &results {
        output.push_str(&format!(
            "{}── {} ──{}\n",
            b, result.section, r
        ));
        for m in &result.matches {
            let display_text = if color && !use_regex {
                m.text.replace(pattern, &format!("{}{}{}", y, pattern, yr))
            } else if color {
                if let Some(ref re) = re {
                    re.replace_all(&m.text, |caps: &regex::Captures| {
                        format!("{}{}{}", y, &caps[0], yr)
                    })
                    .to_string()
                } else {
                    m.text.clone()
                }
            } else {
                m.text.clone()
            };
            output.push_str(&format!("  {}: {}\n", m.line, display_text));
        }
        output.push('\n');
    }

    output.push_str(&format!(
        "{} match{} in {} section{}\n",
        total_matches,
        if total_matches == 1 { "" } else { "es" },
        results.len(),
        if results.len() == 1 { "" } else { "s" },
    ));

    output_with_pager(&output, cli);
    Ok(())
}

//#[cmd_validate]
//# type: function
//# tags: command
//# uses: data_model, function_model, function_indexer, validation_types, parser
//# brief: Implementation of the `validate` command.

fn cmd_validate(
    file: &Path,
    max_section_lines: usize,
    cli: &Cli,
) -> Result<(), MonoError> {
    let mono = parse_file(file)?;
    let index = build_function_index(&mono);
    let fn_to_section = build_fn_to_section_map(&index);

    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    // 1. Header validation
    if mono.header.name.is_none() {
        diagnostics.push(Diagnostic {
            level: DiagnosticLevel::Warning,
            message: "missing 'name' field in file header".to_string(),
            section: None,
            line: Some(0),
        });
    }

    // 2. Duplicate section names
    let mut name_count: HashMap<&str, Vec<usize>> = HashMap::new();
    for s in &mono.sections {
        name_count
            .entry(&s.name)
            .or_default()
            .push(s.marker_line + 1);
    }
    for (name, lines) in &name_count {
        if lines.len() > 1 {
            diagnostics.push(Diagnostic {
                level: DiagnosticLevel::Error,
                message: format!(
                    "duplicate section name: \"{}\" (lines {})",
                    name,
                    lines
                        .iter()
                        .map(|l| l.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                section: Some(name.to_string()),
                line: Some(lines[0]),
            });
        }
    }

    // 3. Missing type field (sections that defaulted to Raw without explicit type)
    // We track this in the parser via SectionBuilder; for now check if type is Raw
    // and the original text doesn't have a type field
    // Simplified: we can just check if there's a //# type: line in the section header range
    for s in &mono.sections {
        let has_type = (s.marker_line + 1..s.body_start_line).any(|i| {
            if i < mono.raw_lines.len() {
                re_header_field()
                    .captures(&mono.raw_lines[i])
                    .map_or(false, |c| &c[1] == "type")
            } else {
                false
            }
        });
        if !has_type {
            diagnostics.push(Diagnostic {
                level: DiagnosticLevel::Warning,
                message: format!("section \"{}\" has no type field", s.name),
                section: Some(s.name.clone()),
                line: Some(s.marker_line + 1),
            });
        }
    }

    // 4. Broken uses references
    let section_names: HashSet<&str> = mono.sections.iter().map(|s| s.name.as_str()).collect();
    for s in &mono.sections {
        for dep in &s.uses {
            if dep.contains(':') {
                // Cross-file reference, skip in Phase 1
                diagnostics.push(Diagnostic {
                    level: DiagnosticLevel::Info,
                    message: format!(
                        "cross-file reference \"{}\" in section \"{}\" (not validated in Phase 1)",
                        dep, s.name
                    ),
                    section: Some(s.name.clone()),
                    line: Some(s.marker_line + 1),
                });
                continue;
            }
            if !section_names.contains(dep.as_str()) {
                diagnostics.push(Diagnostic {
                    level: DiagnosticLevel::Error,
                    message: format!(
                        "broken uses reference: \"{}\" in section \"{}\" (section not found)",
                        dep, s.name
                    ),
                    section: Some(s.name.clone()),
                    line: Some(s.marker_line + 1),
                });
            }
        }
    }

    // 5. Cycle detection
    let cycles = detect_cycles(&mono.sections);
    for cycle in &cycles {
        diagnostics.push(Diagnostic {
            level: DiagnosticLevel::Warning,
            message: format!("dependency cycle: {}", cycle.join(" → ")),
            section: Some(cycle[0].clone()),
            line: None,
        });
    }

    // 6. Section size warnings
    for s in &mono.sections {
        let body_lines = s.body_line_count();
        if body_lines > max_section_lines {
            diagnostics.push(Diagnostic {
                level: DiagnosticLevel::Warning,
                message: format!(
                    "section \"{}\" exceeds {} lines ({} lines)",
                    s.name, max_section_lines, body_lines
                ),
                section: Some(s.name.clone()),
                line: Some(s.marker_line + 1),
            });
        }
    }

    // 7. Stale dependencies (declared in uses but no calls detected)
    for s in &mono.sections {
        let section_call_targets: HashSet<&str> = index
            .call_sites
            .iter()
            .filter(|cs| cs.section_name == s.name)
            .filter_map(|cs| fn_to_section.get(&cs.callee_name).map(|s| s.as_str()))
            .collect();

        for dep in &s.uses {
            if dep.contains(':') {
                continue;
            }
            if section_names.contains(dep.as_str()) && !section_call_targets.contains(dep.as_str())
            {
                diagnostics.push(Diagnostic {
                    level: DiagnosticLevel::Info,
                    message: format!(
                        "possibly stale dependency: \"{}\" declared in uses of \"{}\" but no calls detected",
                        dep, s.name
                    ),
                    section: Some(s.name.clone()),
                    line: None,
                });
            }
        }
    }

    // 8. Missing declarations (calls to sections not listed in uses)
    for s in &mono.sections {
        let declared_deps: HashSet<&str> = s.uses.iter().map(|u| u.as_str()).collect();
        let section_call_targets: HashSet<&str> = index
            .call_sites
            .iter()
            .filter(|cs| cs.section_name == s.name)
            .filter_map(|cs| fn_to_section.get(&cs.callee_name).map(|s| s.as_str()))
            .collect();

        for target in &section_call_targets {
            if *target != s.name && !declared_deps.contains(target) {
                diagnostics.push(Diagnostic {
                    level: DiagnosticLevel::Info,
                    message: format!(
                        "undeclared dependency: section \"{}\" calls functions in \"{}\" but does not list it in uses",
                        s.name, target
                    ),
                    section: Some(s.name.clone()),
                    line: None,
                });
            }
        }
    }

    // Output
    if matches!(cli.format, OutputFormat::Json) {
        let error_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .count();
        let warn_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Warning)
            .count();
        let info_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Info)
            .count();
        let output = serde_json::json!({
            "file": file.file_name().unwrap_or_default().to_string_lossy(),
            "diagnostics": diagnostics,
            "summary": {
                "errors": error_count,
                "warnings": warn_count,
                "info": info_count,
            },
        });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        return Ok(());
    }

    let color = use_color(cli);
    let mut output = String::new();
    output.push_str(&format!(
        "validate: {}\n\n",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));

    if diagnostics.is_empty() {
        output.push_str("  No issues found.\n");
    } else {
        for d in &diagnostics {
            let (level_str, level_color) = match d.level {
                DiagnosticLevel::Error => ("ERROR", RED),
                DiagnosticLevel::Warning => (" WARN", YELLOW),
                DiagnosticLevel::Info => (" INFO", CYAN),
            };
            if color {
                output.push_str(&format!(
                    "  {}{}{}{} {}\n",
                    level_color, BOLD, level_str, RESET, d.message
                ));
            } else {
                output.push_str(&format!("  {} {}\n", level_str, d.message));
            }
        }

        let error_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Error)
            .count();
        let warn_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Warning)
            .count();
        let info_count = diagnostics
            .iter()
            .filter(|d| d.level == DiagnosticLevel::Info)
            .count();
        output.push_str(&format!(
            "\n  {} error{}, {} warning{}, {} info\n",
            error_count,
            if error_count == 1 { "" } else { "s" },
            warn_count,
            if warn_count == 1 { "" } else { "s" },
            info_count,
        ));
    }

    output_with_pager(&output, cli);

    let has_errors = diagnostics
        .iter()
        .any(|d| d.level == DiagnosticLevel::Error);
    if has_errors {
        process::exit(1);
    }

    Ok(())
}

fn detect_cycles(sections: &[Section]) -> Vec<Vec<String>> {
    let section_names: HashSet<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    let adj: HashMap<&str, Vec<&str>> = sections
        .iter()
        .map(|s| {
            let deps: Vec<&str> = s
                .uses
                .iter()
                .filter(|u| !u.contains(':') && section_names.contains(u.as_str()))
                .map(|u| u.as_str())
                .collect();
            (s.name.as_str(), deps)
        })
        .collect();

    let mut cycles = Vec::new();
    let mut visited = HashSet::new();
    let mut in_stack = HashSet::new();
    let mut stack = Vec::new();

    for s in sections {
        if !visited.contains(s.name.as_str()) {
            dfs_cycles(
                s.name.as_str(),
                &adj,
                &mut visited,
                &mut in_stack,
                &mut stack,
                &mut cycles,
            );
        }
    }

    cycles
}

fn dfs_cycles<'a>(
    node: &'a str,
    adj: &HashMap<&'a str, Vec<&'a str>>,
    visited: &mut HashSet<&'a str>,
    in_stack: &mut HashSet<&'a str>,
    stack: &mut Vec<&'a str>,
    cycles: &mut Vec<Vec<String>>,
) {
    visited.insert(node);
    in_stack.insert(node);
    stack.push(node);

    if let Some(neighbors) = adj.get(node) {
        for &neighbor in neighbors {
            if !visited.contains(neighbor) {
                dfs_cycles(neighbor, adj, visited, in_stack, stack, cycles);
            } else if in_stack.contains(neighbor) {
                // Found a cycle
                let cycle_start = stack.iter().position(|&n| n == neighbor).unwrap();
                let mut cycle: Vec<String> =
                    stack[cycle_start..].iter().map(|s| s.to_string()).collect();
                cycle.push(neighbor.to_string());
                cycles.push(cycle);
            }
        }
    }

    stack.pop();
    in_stack.remove(node);
}

//#[cmd_init]
//# type: function
//# tags: command
//# brief: Implementation of the `init` command.

fn cmd_init(
    file: &Path,
    name: Option<&str>,
    description: Option<&str>,
    cli: &Cli,
) -> Result<(), MonoError> {
    if file.exists() {
        return Err(MonoError::FileAlreadyExists(file.to_path_buf()));
    }

    let project_name = name.unwrap_or_else(|| {
        file.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
    });

    let ext = file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("rs");

    let lang = lang_from_extension(ext);
    if lang.is_none() {
        eprintln!(
            "warning: unrecognized extension .{}, using //# prefix",
            ext
        );
    }
    let lang_str = lang.unwrap_or("unknown");

    let desc = description.unwrap_or("A new monobase project.");

    let content = match ext {
        "sv" | "svh" | "v" => format!(
            r#"//# mono 0.1
//# name: {}
//# lang: {}
//# description: {}

//#[imports]
//# type: config
//# brief: Package imports and includes.

//#[top]
//# type: module
//# uses: imports
//# brief: Top-level module.

module top;
endmodule
"#,
            project_name, lang_str, desc
        ),
        _ => format!(
            r#"//# mono 0.1
//# name: {}
//# lang: {}
//# description: {}

//#[imports]
//# type: config
//# brief: Crate-level imports.

//#[main]
//# type: function
//# uses: imports
//# brief: Program entrypoint.

fn main() {{
    println!("Hello, monobase!");
}}
"#,
            project_name, lang_str, desc
        ),
    };

    fs::write(file, &content)?;

    let sections_created = match ext {
        "sv" | "svh" | "v" => vec!["imports", "top"],
        _ => vec!["imports", "main"],
    };

    if matches!(cli.format, OutputFormat::Json) {
        let output = serde_json::json!({
            "file": file.display().to_string(),
            "sections_created": sections_created,
        });
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    } else {
        println!(
            "Created {} with monobase header and {} starter sections.",
            file.display(),
            sections_created.len()
        );
    }

    Ok(())
}

//#[main_dispatch]
//# type: function
//# tags: entrypoint
//# uses: cli_types, parser, function_indexer, cmd_toc, cmd_show, cmd_context, cmd_edit, cmd_search, cmd_validate, cmd_init
//# brief: Program entrypoint: parse CLI args, dispatch to command handlers.

fn main() {
    let cli = Cli::parse();

    let result = match &cli.command {
        Command::Toc {
            file,
            r#type,
            tag,
        } => cmd_toc(file, r#type.as_deref(), tag.as_deref(), &cli),
        Command::Show { file, section } => cmd_show(file, section, &cli),
        Command::Context {
            file,
            section,
            depth,
            expand,
            exclude,
        } => cmd_context(
            file,
            section,
            *depth,
            expand.as_deref(),
            exclude.as_deref(),
            &cli,
        ),
        Command::Edit {
            file,
            section,
            context,
            dry_run,
        } => cmd_edit(file, section, *context, *dry_run, &cli),
        Command::Search {
            file,
            pattern,
            section,
            regex,
        } => cmd_search(file, pattern, section.as_deref(), *regex, &cli),
        Command::Validate {
            file,
            max_section_lines,
        } => cmd_validate(file, *max_section_lines, &cli),
        Command::Init {
            file,
            name,
            description,
        } => cmd_init(file, name.as_deref(), description.as_deref(), &cli),
    };

    if let Err(e) = result {
        eprintln!("error: {}", e);
        process::exit(1);
    }
}

//#[tests]
//# type: test
//# tags: core
//# uses: parser, function_indexer, data_model
//# brief: Unit tests for parser, function indexer, and validation.

#[cfg(test)]
mod tests {
    use super::*;

    const MINIGREP_EXAMPLE: &str = r#"//# mono 0.1
//# name: minigrep
//# lang: rust
//# description: A minimal grep-like tool.

//#[imports]
//# type: config
//# brief: Crate-level imports.

use std::env;
use std::fs;
use std::process;

//#[types]
//# type: type
//# brief: Configuration parsed from CLI arguments.

pub struct Config {
    pub query: String,
    pub filename: String,
    pub case_sensitive: bool,
}

//#[config_parse]
//# type: function
//# tags: cli, parsing
//# uses: types
//# brief: Parse command line arguments into Config.

impl Config {
    pub fn new(args: &[String]) -> Result<Config, &'static str> {
        if args.len() < 3 {
            return Err("not enough arguments");
        }
        let query = args[1].clone();
        let filename = args[2].clone();
        let case_sensitive = env::var("CASE_INSENSITIVE").is_err();
        Ok(Config { query, filename, case_sensitive })
    }
}

//#[search]
//# type: function
//# tags: core
//# uses: types
//# brief: Case-sensitive line search.

pub fn search<'a>(query: &str, contents: &'a str) -> Vec<&'a str> {
    contents.lines()
        .filter(|line| line.contains(query))
        .collect()
}

//#[search_insensitive]
//# type: function
//# tags: core
//# uses: types
//# brief: Case-insensitive line search.

pub fn search_case_insensitive<'a>(query: &str, contents: &'a str) -> Vec<&'a str> {
    let query = query.to_lowercase();
    contents.lines()
        .filter(|line| line.to_lowercase().contains(&query))
        .collect()
}

//#[run]
//# type: function
//# tags: core
//# uses: types, search, search_insensitive
//# brief: Main execution logic.

pub fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let contents = fs::read_to_string(&config.filename)?;
    let results = if config.case_sensitive {
        search(&config.query, &contents)
    } else {
        search_case_insensitive(&config.query, &contents)
    };
    for line in results {
        println!("{}", line);
    }
    Ok(())
}

//#[main]
//# type: function
//# tags: entrypoint
//# uses: config_parse, run
//# brief: Program entrypoint.

fn main() {
    let args: Vec<String> = env::args().collect();
    let config = Config::new(&args).unwrap_or_else(|err| {
        eprintln!("Problem parsing arguments: {}", err);
        process::exit(1);
    });
    if let Err(e) = run(config) {
        eprintln!("Application error: {}", e);
        process::exit(1);
    }
}

//#[test_search]
//# type: test
//# tags: core
//# uses: search, search_insensitive
//# brief: Unit tests for search functions.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_sensitive() {
        let query = "duct";
        let contents = "Rust:\nsafe, fast, productive.\nPick three.\nDuct tape.";
        assert_eq!(vec!["safe, fast, productive."], search(query, contents));
    }

    #[test]
    fn case_insensitive() {
        let query = "rUsT";
        let contents = "Rust:\nTrust me.";
        assert_eq!(
            vec!["Rust:", "Trust me."],
            search_case_insensitive(query, contents)
        );
    }
}
"#;

    #[test]
    fn test_parse_header() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        assert_eq!(mono.header.version, "0.1");
        assert_eq!(mono.header.name.as_deref(), Some("minigrep"));
        assert_eq!(mono.header.lang.as_deref(), Some("rust"));
        assert_eq!(
            mono.header.description.as_deref(),
            Some("A minimal grep-like tool.")
        );
    }

    #[test]
    fn test_parse_sections() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        assert_eq!(mono.sections.len(), 8);

        let names: Vec<&str> = mono.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "imports",
                "types",
                "config_parse",
                "search",
                "search_insensitive",
                "run",
                "main",
                "test_search"
            ]
        );
    }

    #[test]
    fn test_section_types() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        assert_eq!(mono.sections[0].section_type, SectionType::Config);
        assert_eq!(mono.sections[1].section_type, SectionType::Type);
        assert_eq!(mono.sections[2].section_type, SectionType::Function);
        assert_eq!(mono.sections[7].section_type, SectionType::Test);
    }

    #[test]
    fn test_section_uses() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let run_section = mono.sections.iter().find(|s| s.name == "run").unwrap();
        assert_eq!(run_section.uses, vec!["types", "search", "search_insensitive"]);
    }

    #[test]
    fn test_section_tags() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let config_section = mono
            .sections
            .iter()
            .find(|s| s.name == "config_parse")
            .unwrap();
        assert_eq!(config_section.tags, vec!["cli", "parsing"]);
    }

    #[test]
    fn test_section_brief() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let search = mono.sections.iter().find(|s| s.name == "search").unwrap();
        assert_eq!(search.brief.as_deref(), Some("Case-sensitive line search."));
    }

    #[test]
    fn test_function_index_definitions() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let index = build_function_index(&mono);

        let fn_names: Vec<&str> = index.definitions.iter().map(|d| d.name.as_str()).collect();
        assert!(fn_names.contains(&"new"));
        assert!(fn_names.contains(&"search"));
        assert!(fn_names.contains(&"search_case_insensitive"));
        assert!(fn_names.contains(&"run"));
        assert!(fn_names.contains(&"main"));
    }

    #[test]
    fn test_function_index_methods() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let index = build_function_index(&mono);

        let new_fn = index.definitions.iter().find(|d| d.name == "new").unwrap();
        assert!(new_fn.is_method);
        assert_eq!(new_fn.impl_type.as_deref(), Some("Config"));
        assert_eq!(new_fn.section_name, "config_parse");
    }

    #[test]
    fn test_function_call_sites() {
        let mono = parse_content(Path::new("minigrep.rs"), MINIGREP_EXAMPLE).unwrap();
        let index = build_function_index(&mono);
        let fn_to_section = build_fn_to_section_map(&index);

        // The run section should have call sites for search and search_case_insensitive
        let run_calls: Vec<&CallSite> = index
            .call_sites
            .iter()
            .filter(|cs| cs.section_name == "run")
            .filter(|cs| fn_to_section.contains_key(&cs.callee_name))
            .collect();

        let callees: HashSet<&str> = run_calls.iter().map(|cs| cs.callee_name.as_str()).collect();
        assert!(callees.contains("search"));
        assert!(callees.contains("search_case_insensitive"));
    }

    #[test]
    fn test_not_a_monobase_file() {
        let result = parse_content(Path::new("test.rs"), "fn main() {}");
        assert!(result.is_err());
    }

    #[test]
    fn test_edit_distance() {
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("abc", "abd"), 1);
    }

    #[test]
    fn test_find_comment_start() {
        assert_eq!(find_comment_start("let x = 5; // comment"), Some(11));
        assert_eq!(find_comment_start("let s = \"//not comment\""), None);
        assert_eq!(find_comment_start("// full line comment"), Some(0));
        assert_eq!(find_comment_start("no comment here"), None);
    }

    #[test]
    fn test_parse_section_edit_marker() {
        let result = parse_section_edit_marker(
            "// ── mono:section http_get ───────────────────────────────────",
        );
        assert_eq!(result, Some("http_get".to_string()));
        assert_eq!(parse_section_edit_marker("not a marker"), None);
    }

    #[test]
    fn test_cycle_detection() {
        // A -> B -> C -> A (cycle)
        let sections = vec![
            Section {
                name: "a".to_string(),
                section_type: SectionType::Function,
                tags: vec![],
                uses: vec!["b".to_string()],
                visibility: Visibility::Public,
                brief: None,
                asset: vec![],
                lang_override: None,
                inline_annotations: vec![],
                marker_line: 0,
                body_start_line: 1,
                body_end_line: 2,
            },
            Section {
                name: "b".to_string(),
                section_type: SectionType::Function,
                tags: vec![],
                uses: vec!["c".to_string()],
                visibility: Visibility::Public,
                brief: None,
                asset: vec![],
                lang_override: None,
                inline_annotations: vec![],
                marker_line: 2,
                body_start_line: 3,
                body_end_line: 4,
            },
            Section {
                name: "c".to_string(),
                section_type: SectionType::Function,
                tags: vec![],
                uses: vec!["a".to_string()],
                visibility: Visibility::Public,
                brief: None,
                asset: vec![],
                lang_override: None,
                inline_annotations: vec![],
                marker_line: 4,
                body_start_line: 5,
                body_end_line: 6,
            },
        ];
        let cycles = detect_cycles(&sections);
        assert!(!cycles.is_empty());
    }

    #[test]
    fn test_no_cycles() {
        let sections = vec![
            Section {
                name: "a".to_string(),
                section_type: SectionType::Function,
                tags: vec![],
                uses: vec!["b".to_string()],
                visibility: Visibility::Public,
                brief: None,
                asset: vec![],
                lang_override: None,
                inline_annotations: vec![],
                marker_line: 0,
                body_start_line: 1,
                body_end_line: 2,
            },
            Section {
                name: "b".to_string(),
                section_type: SectionType::Function,
                tags: vec![],
                uses: vec![],
                visibility: Visibility::Public,
                brief: None,
                asset: vec![],
                lang_override: None,
                inline_annotations: vec![],
                marker_line: 2,
                body_start_line: 3,
                body_end_line: 4,
            },
        ];
        let cycles = detect_cycles(&sections);
        assert!(cycles.is_empty());
    }

    #[test]
    fn test_section_type_parsing() {
        assert_eq!(
            SectionType::from_str_loose("function"),
            (SectionType::Function, true)
        );
        assert_eq!(
            SectionType::from_str_loose("Function"),
            (SectionType::Function, true)
        );
        assert_eq!(
            SectionType::from_str_loose("unknown_thing"),
            (SectionType::Raw, false)
        );
    }
}
