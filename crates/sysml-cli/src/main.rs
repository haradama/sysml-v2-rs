//! The `sysml` tool: every subcommand a person types.
//!
//! What something other than a person drives -- the MCP server, the
//! reporting a program reads -- is in the library beside this, so that
//! its tests drive it rather than a subprocess.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sysml_cli::report::{self, Said, Severity};
use sysml_syntax::fmt::Layout;
use sysml_syntax::{Diagnostic, Dialect};

use sysml_cli::api;

/// `print!` that stops quietly when the reader has gone.
///
/// `sysml export f.sysml | head`, `sysml check m/ | true`: the reader
/// closes the pipe, and `print!` panics on what is left. Every write to
/// stdout in this file goes through these, so that no command is left
/// out, as some would be if only [`written`] covered it.
macro_rules! out {
    ($($arg:tt)*) => { to_stdout(format_args!($($arg)*)) };
}

/// `println!` that stops quietly when the reader has gone; see [`out!`].
macro_rules! outln {
    () => { to_stdout(format_args!("\n")) };
    ($($arg:tt)*) => { to_stdout(format_args!("{}\n", format_args!($($arg)*))) };
}

/// Write to stdout, or end the run if it cannot be written.
///
/// A closed pipe ends it quietly and successfully, as [`written`] does:
/// stopping is what the reader asked for. Any other failure -- a full
/// disk behind a redirect -- is said, and the run fails.
fn to_stdout(args: std::fmt::Arguments<'_>) {
    use std::io::Write as _;
    let failed = {
        let mut out = std::io::stdout().lock();
        // flushed as well: what does not end its line is held back, and
        // a failure to write it at the end of the run goes unsaid
        out.write_fmt(args).and_then(|()| out.flush()).err()
    };
    if let Some(err) = failed {
        stdout_failed(&err);
    }
}

/// End the run over a write to stdout that failed; see [`to_stdout`].
fn stdout_failed(err: &std::io::Error) -> ! {
    if err.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("error: cannot write to stdout: {err}");
    std::process::exit(1);
}

fn parse_file(path: &Path, text: &str) -> sysml_syntax::Parse {
    let dialect = path
        .extension()
        .and_then(|e| e.to_str())
        .map(Dialect::from_extension)
        .unwrap_or_default();
    sysml_syntax::parse_dialect(text, dialect)
}

/// What `--version` prints.
///
/// The standard library moves with the specification, so which release a
/// model was resolved against is part of what produced an answer. Built
/// once rather than `concat!`ed: the release is a `const` in another crate
/// and `concat!` takes literals.
fn version() -> &'static str {
    static IT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    IT.get_or_init(|| {
        format!(
            "{} (standard library {})",
            env!("CARGO_PKG_VERSION"),
            sysml_stdlib::RELEASE
        )
    })
}

#[derive(Parser)]
#[command(name = "sysml", version = version(), about = "SysML v2 command-line tools")]
struct Cli {
    /// How findings are reported: for a person, or as JSON for a program
    #[arg(long, value_enum, default_value_t = Format::Text, global = true)]
    format: Format,
    /// Resolve against no standard library at all, not even the copy
    /// built in -- which is what a model looks like to a tool that
    /// cannot find one
    #[arg(long, global = true)]
    no_library: bool,
    /// Whether findings are coloured: by default when a terminal is
    /// reading them and `NO_COLOR` is unset
    #[arg(long, value_enum, default_value_t = Colour::Auto, global = true)]
    color: Colour,
    #[command(subcommand)]
    command: Command,
}

/// What `parse`, `check`, `stats` and `fmt --check` report in. The
/// artifacts of `export`, `diagram` and `rustgen` are machine-readable
/// already and are unaffected.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Command {
    /// Parse .sysml/.kerml files and report syntax errors
    Parse {
        /// Files to parse
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Dump the syntax tree of each file
        #[arg(long)]
        tree: bool,
    },
    /// Parse files, build the element model and print element counts by kind
    Stats {
        /// Files to analyze, or `.kpar` project archives of them
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Parse files (or the models of a `.kpar` project archive), build the
    /// element model and write standard interchange JSON to stdout (or a
    /// file, a directory or a `.kpar`)
    Export {
        /// Files to export
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Resolve names against these files or directories too
        #[arg(long)]
        library: Vec<PathBuf>,
        /// Write the library into the document as well, marked
        /// `isLibraryElement` -- a document that stands on its own,
        /// rather than one whose references into the library are for the
        /// reader to resolve
        #[arg(long)]
        include_library: bool,
        /// Write to this file instead of stdout. Each input file is a root
        /// namespace, written one after another; a directory or a `.kpar`
        /// (a KerML project archive) is given a model interchange file for
        /// each instead
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// The version a `.kpar` states of its project in `.project.json`,
        /// which is the project's to say
        #[arg(long, value_name = "VERSION", default_value = "0.0.0")]
        project_version: String,
    },
    /// Format .sysml/.kerml files (prints to stdout by default)
    Fmt {
        /// Files to format
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Rewrite the files in place
        #[arg(short, long)]
        write: bool,
        /// Exit non-zero if any file is not already formatted; writes
        /// nothing, so it cannot be had with `--write`
        #[arg(long, conflicts_with = "write")]
        check: bool,
        /// Columns a line may reach before it is broken at the readiest
        /// joint of what is on it; 0 leaves every line as long as it comes
        #[arg(long, default_value_t = 100, value_name = "COLUMNS")]
        width: usize,
    },
    /// Load files (or directories) into one workspace, resolve all names and
    /// report unresolved references, then check what the specification
    /// requires of a model whose names all resolve (against the standard
    /// library built in, or one named as a path)
    Check {
        /// Files or directories to load
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Show each unresolved reference (up to N; 0 = all)
        #[arg(long, default_value_t = 20)]
        show: usize,
    },
    /// What the model implies for code, in no language in particular:
    /// every definition's shape, its features with their multiplicities
    /// and what they bottom out in, and what happens in it
    Plan {
        /// Files or directories to plan
        #[arg(required_unless_present = "schema")]
        paths: Vec<PathBuf>,
        /// Print the JSON schema of a plan -- what a generator reads --
        /// and stop
        #[arg(long)]
        schema: bool,
    },
    /// Load files (or directories), resolve names and render the definitions
    /// and their specializations as an SVG diagram
    Diagram {
        /// Files or directories to draw
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Also load these files or directories so names resolve against
        /// them, without drawing their definitions (e.g. sysml.library)
        #[arg(long)]
        library: Vec<PathBuf>,
        /// Draw the internal structure of this definition -- the parts it is
        /// assembled from and the connections between them -- instead of the
        /// definitions themselves
        #[arg(long, value_name = "NAME")]
        internal: Option<String>,
        /// Draw the membership hierarchy as an indented tree instead of a
        /// diagram of relationships
        #[arg(long, conflicts_with = "internal")]
        browser: bool,
        /// Draw the interaction this definition declares as a sequence
        /// view: a lifeline per participant and the messages between them
        #[arg(long, value_name = "NAME", conflicts_with_all = ["internal", "browser"])]
        sequence: Option<String>,
        /// How the drawing is painted: a skin that ships (`default`,
        /// `mono`, `contrast`) or a JSON file saying what to paint it in
        #[arg(long, value_name = "NAME|FILE")]
        skin: Option<String>,
        /// Write to this file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Read standard interchange JSON back into a model: what `export`
    /// writes, and what a SysML v2 API & Services model server hands out
    Import {
        /// The interchange document, or a `.kpar` project archive of them
        json: PathBuf,
        /// Draw it instead of counting it: the definitions it holds and
        /// the specializations between them, as SVG
        #[arg(long, value_name = "FILE")]
        diagram: Option<PathBuf>,
        /// How the drawing is painted: a skin that ships (`default`,
        /// `mono`, `contrast`) or a JSON file saying what to paint it in
        #[arg(long, value_name = "NAME|FILE", requires = "diagram")]
        skin: Option<String>,
        /// Write it as the textual notation to this file instead of
        /// counting it (`-` for stdout); what the notation cannot say is
        /// marked `// not written` in the text and listed on stderr
        #[arg(short, long, value_name = "FILE", conflicts_with = "diagram")]
        output: Option<PathBuf>,
    },
    /// Import a Rust crate's public API as a SysML package with `@code`
    /// binding metadata, from the JSON `cargo +nightly rustdoc --
    /// -Zunstable-options --output-format json` writes
    ImportRust {
        /// The crate's rustdoc JSON file
        json: PathBuf,
        /// Name of the generated package (default: derived from the crate)
        #[arg(long)]
        package: Option<String>,
        /// Write the surface the crate is read as -- the JSON
        /// `import-code` reads, which is what an importer for any other
        /// language writes -- instead of the SysML
        #[arg(long)]
        surface: bool,
        /// Write to this file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Import code in any language as a SysML package with `@code`
    /// binding metadata. Reads a surface -- what `import-rust --surface`
    /// writes for a crate, as JSON, and what an importer for any other
    /// language writes the same way -- or runs that importer on source
    /// files: `sysml-import-<LANG>` from PATH, which may write the JSON
    /// or the SysML itself. Either way the package is checked before it
    /// is written
    ImportCode {
        /// A surface JSON file, or the source files an importer reads
        #[arg(required_unless_present = "schema")]
        inputs: Vec<PathBuf>,
        /// Which importer reads the inputs: `sysml-import-<LANG>` from
        /// PATH (default: named after the inputs' extension)
        #[arg(long, value_name = "LANG")]
        lang: Option<String>,
        /// Run this command on the inputs instead, split as a shell
        /// would split it
        #[arg(long, value_name = "COMMAND", conflicts_with = "lang")]
        via: Option<String>,
        /// Name of the package written (default: what the surface says,
        /// or derived from its module)
        #[arg(long)]
        package: Option<String>,
        /// Write to this file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Print the JSON schema of a surface and stop
        #[arg(long)]
        schema: bool,
    },
    /// Generate code in any language from a resolved model, through the
    /// generator for that language: `sysml-gen-<LANG>` from PATH, handed
    /// the plan -- what the model implies for code, in no language in
    /// particular, as `plan` prints it -- on standard input and writing
    /// the code on standard output. `--lang rust` is the generator built
    /// in, which is what `rustgen` runs
    Codegen {
        /// Files or directories holding the model to generate for
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Also load these files or directories so names resolve, without
        /// generating for them (imported API packages, libraries)
        #[arg(long)]
        library: Vec<PathBuf>,
        /// Which generator writes the code: `sysml-gen-<LANG>` from PATH,
        /// or `rust` for the one built in
        #[arg(long, value_name = "LANG", required_unless_present = "via")]
        lang: Option<String>,
        /// Run this command as the generator instead, split as a shell
        /// would split it
        #[arg(long, value_name = "COMMAND", conflicts_with = "lang")]
        via: Option<String>,
        /// Write to this file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Generate Rust from a resolved model: parts become structs and the
    /// `perform`ed actions of imported `@code`-bound APIs become methods
    Rustgen {
        /// Files or directories holding the model to generate for
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Also load these files or directories so names resolve, without
        /// generating for them (imported API packages, libraries)
        #[arg(long)]
        library: Vec<PathBuf>,
        /// Write to this file instead of stdout
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Speak the Model Context Protocol over stdin and stdout, so an
    /// agent can ask whether a model parses and resolves, what names are
    /// legal at a point, what shape a definition has, what the standard
    /// library declares, and can have an existing Rust API stated as
    /// SysML or the Rust a model implies written for it
    Mcp {
        /// The standard library, so that references into it resolve;
        /// `SYSML_LIBRARY_PATH` says the same thing
        #[arg(long)]
        library: Option<PathBuf>,
        /// The model being worked on, so a call that names no source of
        /// its own is about it and one that names a file is read against
        /// the rest; `SYSML_PROJECT_PATH` says the same thing, as a path
        /// list. Given more than once, the roots are one project: a
        /// platform checked out beside the model is a second root
        #[arg(long)]
        project: Vec<PathBuf>,
    },
    /// Talk to a SysML v2 API & Services model server
    Api {
        #[command(subcommand)]
        what: ApiCommand,
        /// Base URL of the model server
        #[arg(long, default_value = "http://localhost:9000", global = true)]
        server: String,
        /// Give up on a request that has taken this long, in seconds
        #[arg(long, default_value_t = 30, global = true, value_name = "SECONDS")]
        timeout: u64,
    },
    /// Parse every .sysml/.kerml file under a directory and report the
    /// success rate (used to track grammar coverage against the official
    /// SysML-v2-Release corpus)
    Corpus {
        /// Directory to scan recursively
        dir: PathBuf,
        /// Show the N files with the most errors
        #[arg(long, default_value_t = 10)]
        worst: usize,
        /// List every failing file
        #[arg(long)]
        failures: bool,
    },
}

#[derive(Subcommand)]
enum ApiCommand {
    /// List the projects the server holds
    Projects,
    /// Show one project
    Project {
        /// Project id
        project: String,
    },
    /// Create a project
    NewProject {
        /// What to call it
        name: String,
    },
    /// List the commits of one project
    Commits {
        /// Project id
        project: String,
    },
    /// List the elements of one commit
    Elements {
        /// Project id
        project: String,
        /// Commit id
        commit: String,
    },
    /// Show one element of one commit
    Element {
        /// Project id
        project: String,
        /// Commit id
        commit: String,
        /// Element id
        element: String,
    },
    /// Export a model and send it to the server as a new commit
    Push {
        /// Files or directories holding the model
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Project to commit to
        #[arg(long)]
        project: String,
        /// What the commit is for
        #[arg(long, default_value = "sysml push")]
        message: String,
        /// Resolve names against these files or directories too
        #[arg(long)]
        library: Vec<PathBuf>,
        /// Send the library along as well, marked `isLibraryElement`.
        /// Without this the commit is the model, and its references into
        /// the library are for the server to resolve
        #[arg(long)]
        include_library: bool,
    },
}

/// Whether findings are coloured, asked once.
///
/// `check`, `parse`, `export` and `api push` can all print a finding and
/// none of them is about display. Threading a bool down four call chains
/// to reach the one line that draws it puts a display decision in the
/// signature of everything, so it is settled before any command runs.
static COLOUR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// When to colour what is said to a person.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Colour {
    /// When a terminal is reading, and `NO_COLOR` is unset.
    Auto,
    Always,
    Never,
}

impl Colour {
    /// Whether to colour, now, on this stream.
    ///
    /// Findings go to stderr, so that is the stream to ask: colouring by what
    /// stdout happens to be gives a person escape codes in a log. `NO_COLOR`
    /// is honoured -- said once, it should not have to be said per tool.
    fn wanted(self) -> bool {
        match self {
            Colour::Always => true,
            Colour::Never => false,
            Colour::Auto => {
                std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
            }
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let format = cli.format;
    let bare = cli.no_library;
    COLOUR
        .set(cli.color.wanted())
        .expect("set once, before any command");
    match cli.command {
        Command::Parse { files, tree } => parse_files(&files, tree, format),
        Command::Stats { files } => stats(&files, format),
        Command::Export {
            files,
            library,
            include_library,
            output,
            project_version,
        } => export(
            &files,
            &library,
            output.as_deref(),
            &project_version,
            bare,
            include_library,
            format,
        ),
        Command::Fmt {
            files,
            write,
            check,
            width,
        } => fmt(&files, write, check, format, Layout { width }),
        Command::Check { paths, show } => check(&paths, show, format, bare),
        Command::Import {
            json,
            diagram,
            skin,
            output,
        } => {
            let painted = match skin.as_deref().map(read_skin) {
                Some(Ok(skin)) => skin,
                Some(Err(why)) => {
                    eprintln!("error: {why}");
                    return ExitCode::FAILURE;
                }
                None => sysml_diagram::Skin::default(),
            };
            if let Some(refused) = [diagram.as_deref(), output.as_deref()]
                .into_iter()
                .find_map(|it| over_a_source("import", format, it, &[std::slice::from_ref(&json)]))
            {
                return refused;
            }
            import(
                &json,
                diagram.as_deref(),
                output.as_deref(),
                painted,
                format,
                bare,
            )
        }
        Command::Plan { paths, schema } => plan(&paths, format, bare, schema),
        Command::Diagram {
            paths,
            library,
            internal,
            browser,
            sequence,
            skin,
            output,
        } => {
            // the flags name one drawing between them; clap allows more
            // than one to be given and the innermost wins, in the order
            // the arguments are read here
            let view = match (internal.as_deref(), browser, sequence.as_deref()) {
                (_, true, _) => View::Browser,
                (_, _, Some(name)) => View::Sequence(name),
                (Some(name), _, _) => View::Internal(name),
                _ => View::Definitions,
            };
            let skin = match skin.as_deref().map(read_skin) {
                Some(Ok(skin)) => skin,
                Some(Err(why)) => {
                    return refuse("diagram", format, &why);
                }
                None => sysml_diagram::Skin::default(),
            };
            if let Some(refused) =
                over_a_source("diagram", format, output.as_deref(), &[&paths, &library])
            {
                return refused;
            }
            diagram(
                &paths,
                &library,
                view,
                output.as_deref(),
                bare,
                skin,
                format,
            )
        }
        Command::ImportRust {
            json,
            package,
            surface,
            output,
        } => import_rust(
            &json,
            package.as_deref(),
            surface,
            output.as_deref(),
            format,
        ),
        Command::ImportCode {
            output,
            schema: true,
            ..
        } => {
            let schema = serde_json::to_string_pretty(&sysml_rust::surface::schema())
                .expect("a schema is JSON");
            emitted(
                "import-code",
                format,
                &format!("{schema}\n"),
                output.as_deref(),
                "the schema of a surface",
            )
        }
        Command::ImportCode {
            inputs,
            lang,
            via,
            package,
            output,
            schema: false,
        } => import_code(
            &inputs,
            lang.as_deref(),
            via.as_deref(),
            package.as_deref(),
            output.as_deref(),
            bare,
            format,
        ),
        Command::Codegen {
            paths,
            library,
            lang,
            via,
            output,
        } => codegen(
            &paths,
            &library,
            lang.as_deref(),
            via.as_deref(),
            output.as_deref(),
            bare,
            format,
        ),
        Command::Rustgen {
            paths,
            library,
            output,
        } => rustgen(&paths, &library, output.as_deref(), bare, format),
        Command::Mcp { library, project } => {
            // an agent's launcher often has nowhere to put a flag, so the
            // environment says it too -- the language server reads the
            // same variable
            let library =
                library.or_else(|| std::env::var_os("SYSML_LIBRARY_PATH").map(Into::into));
            let project: Vec<PathBuf> = match project.is_empty() {
                true => std::env::var_os("SYSML_PROJECT_PATH")
                    .map(|list| std::env::split_paths(&list).collect())
                    .unwrap_or_default(),
                false => project,
            };
            // A project that is not a directory to read is refused here, at
            // startup, where the launcher reads stderr and the exit code.
            // Taken as given, it would start a server with nothing in its
            // project, and every call after would say to start the server
            // with `--project` -- the very thing it was started with.
            if let Some(refused) = project
                .iter()
                .find_map(|root| sysml_cli::mcp::refuse_project(root))
            {
                eprintln!("error: {refused}");
                return ExitCode::FAILURE;
            }
            let roots: Vec<&Path> = project.iter().map(PathBuf::as_path).collect();
            // there is nowhere to report a failure to write: the only
            // way this ends badly is the client going away mid-answer,
            // and the exit code is what its launcher reads
            // `--no-library` wins over a library named as well
            let library = library.as_deref().filter(|_| !bare);
            let mut server = sysml_cli::mcp::Server::with_roots(library, &roots, !bare);
            sysml_cli::mcp::serve(
                &mut server,
                std::io::BufReader::new(std::io::stdin()),
                std::io::stdout(),
            )
            .map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS)
        }
        Command::Api {
            what,
            server,
            timeout,
        } => api_command(
            &server,
            std::time::Duration::from_secs(timeout),
            &what,
            format,
            bare,
        ),
        Command::Corpus {
            dir,
            worst,
            failures,
        } => corpus(&dir, worst, failures, format),
    }
}

/// The text at `path`, or the texts of the models in it where it is a
/// project archive, each under the name that says its dialect.
fn texts_at(path: &Path) -> Result<Vec<(PathBuf, String)>, Unreadable> {
    let failed = |verb, error: String| Unreadable {
        path: path.display().to_string(),
        verb,
        error,
    };
    if !is_archive(path) {
        let text = std::fs::read_to_string(path).map_err(|err| failed("read", err.to_string()))?;
        return Ok(vec![(path.to_path_buf(), text)]);
    }
    let bytes = std::fs::read(path).map_err(|err| failed("read", err.to_string()))?;
    let archive = sysml_cli::kpar::read(&bytes).map_err(|why| failed("read", why))?;
    let texts = archive.texts().map_err(|why| failed("load", why))?;
    Ok(texts
        .into_iter()
        .map(|(member, text)| (path.join(member), text.to_string()))
        .collect())
}

fn stats(files: &[PathBuf], format: Format) -> ExitCode {
    let mut counts: std::collections::BTreeMap<&'static str, usize> = Default::default();
    let mut total = 0usize;
    let mut errors = 0usize;
    for path in files {
        let texts = match texts_at(path) {
            Ok(texts) => texts,
            Err(unreadable) => return unreadable.stop("stats", format),
        };
        for (name, text) in texts {
            let parse = parse_file(&name, &text);
            errors += parse.errors().len();
            let (model, _roots) = sysml_model::build_model(&parse);
            total += model.len();
            for id in model.ids() {
                *counts.entry(model.kind(id).name()).or_default() += 1;
            }
        }
    }
    if format == Format::Json {
        report(serde_json::json!({
            "command": "stats",
            "ok": errors == 0,
            "unreadable": [],
            "elements": total,
            "parse_errors": errors,
            "counts": counts,
        }));
    } else {
        let mut rows: Vec<_> = counts.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        for (kind, n) in rows {
            outln!("{n:6}  {kind}");
        }
        outln!("{total:6}  total elements ({errors} parse error(s))");
    }
    // counting the elements of a file that did not parse is counting
    // what the parser guessed at, and `parse` and `check` already exit
    // non-zero on one; a script that runs all three reads them alike
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn export(
    files: &[PathBuf],
    library: &[PathBuf],
    output: Option<&Path>,
    version: &str,
    bare: bool,
    whole: bool,
    format: Format,
) -> ExitCode {
    if let Some(refused) = over_a_source("export", format, output, &[files, library]) {
        return refused;
    }
    let (ws, extras, borrowed) = match resolved(files, library, bare, whole, "export", format) {
        Ok(resolved) => resolved,
        Err(refused) => return refused,
    };
    // "Each root namespace shall correspond with a model interchange
    // file" (KerML 10.4.1), and several of them are a project. Asked for a
    // project archive or a directory, that is what is written: a file for
    // each. One file or stdout holds them one after another, each whole.
    let apart = output.filter(|path| is_archive(path) || path.is_dir());
    if let Some(path) = apart {
        return export_apart(&ws, &extras, path, version, format);
    }
    // Written straight out, an element at a time. A model of the standard
    // library is large and the document of it is far larger as text;
    // built whole in between, as a `serde_json::Value`, it is larger
    // still. There is nothing to be done about how long the text is,
    // and nothing that wants the rest.
    match output {
        Some(path) => {
            // A serde error over a writer carries the writer's own, so
            // the one message covers a disk that filled halfway through
            // as well as one that was never writable.
            let wrote: serde_json::Result<usize> = std::fs::File::create(path)
                .map_err(serde_json::Error::io)
                .and_then(|file| {
                    let mut out = std::io::BufWriter::new(file);
                    let written = sysml_interchange::write_json(ws.model(), &extras, &mut out)?;
                    std::io::Write::flush(&mut out).map_err(serde_json::Error::io)?;
                    Ok(written)
                });
            let written = match wrote {
                Ok(written) => written,
                Err(err) => {
                    let why = format!("cannot write {}: {err}", path.display());
                    return refuse("export", format, &why);
                }
            };
            eprintln!("wrote {written} element(s) to {}", path.display());
            if let Some(note) = library_share(borrowed) {
                eprintln!("{note}");
            }
        }
        None => {
            use std::io::Write as _;
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            // what fails here is the writing -- the model is built and
            // serializes -- and `| head` closes the pipe, so a failure
            // here is expected and must not panic as though the model
            // were at fault
            let failed = sysml_interchange::write_json(ws.model(), &extras, &mut out)
                .map_err(std::io::Error::from)
                // the newline `println!` would put on the end of it
                .and_then(|_| out.write_all(b"\n"))
                .and_then(|()| out.flush())
                .err();
            if let Some(err) = failed {
                drop(out);
                stdout_failed(&err);
            }
        }
    }
    ExitCode::SUCCESS
}

/// Each root namespace as a model interchange file of its own, in a
/// directory or in a project archive (`.kpar`, KerML 10.3).
///
/// A file is named for the one its root namespace was written in. The
/// archive says which standard library projects it uses -- "every element
/// referenced in a model interchange file in a project interchange file
/// shall either also be contained in a model interchange file in that
/// project interchange file, or in one of the projects referenced in the
/// usage list" -- unless the library is written into it.
fn export_apart(
    ws: &sysml_semantics::Workspace,
    extras: &sysml_interchange::Extras,
    path: &Path,
    version: &str,
    format: Format,
) -> ExitCode {
    let mut taken = std::collections::HashSet::new();
    let mut documents = Vec::new();
    let mut kerml = true;
    for (file, document) in sysml_interchange::to_json_each(ws.model(), extras) {
        let source = Path::new(ws.file_name(file));
        kerml &= source.extension().is_some_and(|it| it == "kerml");
        let stem = source
            .file_stem()
            .map_or_else(|| "model".into(), |it| it.to_string_lossy().into_owned());
        let mut name = format!("{stem}.json");
        let mut again = 1;
        while !taken.insert(name.clone()) {
            again += 1;
            name = format!("{stem}-{again}.json");
        }
        documents.push((name, document));
    }
    let elements: usize = documents
        .iter()
        .map(|(_, document)| document.as_array().map_or(0, Vec::len))
        .sum();
    let refused = |err: std::io::Error| {
        let why = format!("cannot write {}: {err}", path.display());
        refuse("export", format, &why)
    };
    if path.is_dir() {
        for (name, document) in &documents {
            let mut text = serde_json::to_vec_pretty(document).expect("JSON of JSON");
            text.push(b'\n');
            if let Err(err) = std::fs::write(path.join(name), text) {
                return refused(err);
            }
        }
    } else {
        // the library's projects the model was resolved against, where
        // they are not written into the archive themselves
        let mut usage: Vec<String> = Vec::new();
        for (file, members) in extras.documents.iter().enumerate() {
            if !members.iter().all(|it| extras.omitted.contains(it)) || members.is_empty() {
                continue;
            }
            let directory = Path::new(ws.file_name(file))
                .parent()
                .and_then(|it| it.file_name())
                .map(|it| it.to_string_lossy().into_owned())
                .unwrap_or_default();
            usage.extend(
                sysml_cli::kpar::library_project(&directory).filter(|it| !usage.contains(it)),
            );
        }
        usage.sort();
        let name = path
            .file_stem()
            .map_or_else(|| "project".into(), |it| it.to_string_lossy().into_owned());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |it| it.as_secs());
        let metamodel = match kerml && !documents.is_empty() {
            true => "https://www.omg.org/spec/KerML/20250201",
            false => "https://www.omg.org/spec/SysML/20250201",
        };
        // a version is the project's to state and not this tool's to
        // make up: `--project-version`, and the first one there can be
        // until it is told another
        let archive = sysml_cli::kpar::write(
            &name,
            version,
            &usage,
            metamodel,
            &sysml_cli::kpar::iso8601(now),
            &documents,
        );
        if let Err(err) = std::fs::write(path, archive) {
            return refused(err);
        }
    }
    eprintln!(
        "wrote {elements} element(s) in {} model interchange file(s) to {}",
        documents.len(),
        path.display()
    );
    ExitCode::SUCCESS
}

/// The model of `files`, resolved against `library`, and what only the
/// resolver knows about it.
///
/// `sysml export` writes this out and `sysml api push` sends it, so both
/// mean the same thing by a model. The count is the part of it that is a
/// library's rather than the model's.
fn resolved(
    files: &[PathBuf],
    library: &[PathBuf],
    bare: bool,
    whole: bool,
    command: &str,
    format: Format,
) -> Result<(sysml_semantics::Workspace, sysml_interchange::Extras, usize), ExitCode> {
    // resolve before serializing: the reified typings and specializations
    // are what the interchange derives inheritance and types from
    let mut ws = sysml_semantics::Workspace::new();
    let stop = |unreadable: Unreadable| unreadable.stop(command, format);
    load_paths(&mut ws, files).map_err(stop)?;
    let own = ws.file_count();
    load_paths(&mut ws, library).map_err(stop)?;
    ensure_library(&mut ws, bare).map_err(stop)?;
    // parse diagnostics still get printed while exporting
    let mut broken = Vec::new();
    for file in 0..own {
        let parse = ws.file_parse(file);
        let text = parse.syntax().text().to_string();
        for diagnostic in parse.errors() {
            print_diagnostic(Path::new(ws.file_name(file)), &text, diagnostic);
        }
        if !parse.ok() {
            broken.push(ws.file_name(file));
        }
    }
    // A file the parser could not follow is missing whole declarations,
    // so what would be exported is not the model that was written. In a
    // file of its own that is merely wrong; `api push` sends the same
    // export to a server, where a declaration that failed to parse and
    // one that was deleted look exactly alike.
    if !broken.is_empty() {
        let found = serde_json::json!({ "broken": broken });
        return Err(fell_short(command, format, found));
    }
    ws.resolve_all();
    // A name that resolves to nothing is a relationship the document does
    // not hold, and nothing in the document says it is missing. Said, and
    // no more than said: a model being written is exported all the same,
    // and what reads the exit code reads the one it always has.
    let missing = ws.unresolved().iter().filter(|it| it.file < own).count();
    if missing > 0 {
        eprintln!(
            "warning: {missing} name(s) in this model resolve to nothing, so what they type or \
             relate is missing from the document; `sysml check` says where they are"
        );
    }
    // the implied specializations resolution reasons with become part of
    // the model, the way the standard interchanges them
    ws.materialize_implied();

    // what only the resolver knows: imported memberships, import targets,
    // which file each declaration was written in and where, and which
    // elements came in as library models
    let mut extras = sysml_cli::exchange::extras(&mut ws, |file| file >= own);
    // A model is resolved against a library and is not made of one. A few
    // elements exported with the standard library beside them would write
    // all of it too, and `sysml api push` would send every element.
    //
    // What the model refers to across that line stays the `@id` it always
    // is. For the standard library those are the ones KerML 9.1 makes
    // normative, so anybody holding that library reads the reference alike
    // -- how the standard refers to an element another project holds.
    // `--include-library` writes a document that stands on its own.
    if !whole {
        extras.omitted = extras.library.clone();
    }

    let borrowed = match whole {
        true => extras.library.len(),
        false => 0,
    };
    Ok((ws, extras, borrowed))
}

/// The model of `files` as interchange JSON, whole.
///
/// What `sysml api push` sends, which is a body rather than a file. The
/// counts are the document's and the part of it that is a library's.
fn exported(
    files: &[PathBuf],
    library: &[PathBuf],
    bare: bool,
    whole: bool,
    format: Format,
) -> Result<(serde_json::Value, usize, usize), ExitCode> {
    let (ws, extras, borrowed) = resolved(files, library, bare, whole, "api push", format)?;
    // what was written, rather than what was loaded: the library the
    // model resolved against is in the second and not the first
    let json = sysml_interchange::to_json_with(ws.model(), &extras);
    let written = json.as_array().map_or(0, Vec::len);
    Ok((json, written, borrowed))
}

fn fmt(
    files: &[PathBuf],
    write: bool,
    check_only: bool,
    format: Format,
    layout: Layout,
) -> ExitCode {
    let mut dirty = 0usize;
    let mut unformatted = Vec::new();
    let mut broken = Vec::new();
    // A file that cannot be read or written stops nothing: the rest are
    // formatted all the same, and each failure is said. Stopping at the
    // first would leave the order of the arguments deciding which files
    // were rewritten, and `--format json` saying nothing at all.
    let mut unreadable = Vec::new();
    let mut unwritten = Vec::new();
    // Where a program reads stdout it is handed the text or the report of
    // what went wrong, and not the one in front of the other: what is
    // formatted waits until every file has been.
    let mut waiting = String::new();
    let failed = |path: &Path, verb, err: std::io::Error| {
        let failed = Unreadable {
            path: path.display().to_string(),
            verb,
            error: err.to_string(),
        };
        failed.say();
        failed.json()
    };
    for path in files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                unreadable.push(failed(path, "read", err));
                continue;
            }
        };
        // Re-spacing a file the parser could not follow can move where a quote or
        // comment ends -- `package Name' {` runs the quote on to the next one --
        // and putting the tokens back differently puts the name somewhere else.
        // That is no formatting of the file, whether it is written over the
        // modeller's, printed for them to paste or checked, so each refuses it
        // the same way -- as the language server answers nothing for one.
        let parse = parse_file(path, &text);
        if !parse.ok() {
            eprintln!(
                "error: {} does not parse; `sysml parse` says where",
                path.display()
            );
            broken.push(path.display().to_string());
            continue;
        }
        // the tree is what the formatter reads, and this one is already in
        // hand: formatting from the text would parse the file again
        let formatted = sysml_syntax::fmt::format_parsed_with(&parse, layout);
        if check_only {
            if formatted != text {
                if format == Format::Text {
                    eprintln!("{}: not formatted", path.display());
                }
                unformatted.push(path.display().to_string());
                dirty += 1;
            }
        } else if write {
            if formatted != text {
                match std::fs::write(path, &formatted) {
                    Ok(()) => eprintln!("formatted {}", path.display()),
                    Err(err) => unwritten.push(failed(path, "write", err)),
                }
            }
        } else if format == Format::Json {
            waiting.push_str(&formatted);
        } else {
            out!("{formatted}");
        }
    }
    let ok = dirty == 0 && broken.is_empty() && unreadable.is_empty() && unwritten.is_empty();
    // `--write` refuses a file it could not parse and exits non-zero
    // for it, so the JSON has to name it too -- otherwise a program is
    // told nothing is wrong and handed a failure
    if ok && !waiting.is_empty() {
        out!("{waiting}");
    } else if format == Format::Json && (check_only || write || !ok) {
        report(serde_json::json!({
            "command": "fmt",
            "ok": ok,
            "unreadable": unreadable,
            "unwritten": unwritten,
            "unformatted": unformatted,
            "broken": broken,
        }));
    }
    if !ok {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// A path a command was given and could not take in. The command says
/// so in the form its `--format` calls for, which is why this is handed
/// back rather than printed here.
struct Unreadable {
    path: String,
    /// `read` for a file, `load` for a directory -- a directory is read
    /// as a whole, and the error names the file that stopped it
    verb: &'static str,
    error: String,
}

impl Unreadable {
    /// Refuse to go on because `path` could not be read, said the way
    /// `command` says things. Every command's JSON carries an
    /// `unreadable` list, so a program that watches for one watches for
    /// all of them.
    fn refuse(path: &Path, error: std::io::Error, command: &str, format: Format) -> ExitCode {
        Unreadable {
            path: path.display().to_string(),
            verb: "read",
            error: error.to_string(),
        }
        .stop(command, format)
    }

    /// Say this and stop, the way `command` says things: the same
    /// `unreadable` list [`Unreadable::refuse`] gives, for a path that
    /// was found unreadable while loading.
    fn stop(&self, command: &str, format: Format) -> ExitCode {
        self.say();
        if format == Format::Json {
            report(serde_json::json!({
                "command": command,
                "ok": false,
                "unreadable": [self.json()],
            }));
        }
        ExitCode::FAILURE
    }

    fn say(&self) {
        let Unreadable { path, verb, error } = self;
        eprintln!("error: cannot {verb} {path}: {error}");
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "path": self.path, "error": self.error })
    }
}

/// Refuse to go on, said the way `command` says things: a sentence on
/// stderr, and under `--format json` the document every command's failure
/// is -- `ok`, the `unreadable` list, and here the sentence as `error`.
fn refuse(command: &str, format: Format, error: &str) -> ExitCode {
    eprintln!("error: {error}");
    fell_short(command, format, serde_json::json!({ "error": error }))
}

/// That `command` failed over something already said on stderr: the same
/// for a program, with what `found` adds to it.
fn fell_short(command: &str, format: Format, found: serde_json::Value) -> ExitCode {
    if format == Format::Json {
        let mut said = serde_json::json!({
            "command": command,
            "ok": false,
            "unreadable": [],
        });
        for (key, value) in found.as_object().into_iter().flatten() {
            said[key] = value.clone();
        }
        report(said);
    }
    ExitCode::FAILURE
}

/// Refuse to write `output` where it is one of the files read for it.
///
/// `sysml export m.sysml -o m.sysml` would put the JSON where the model
/// was, and the model would be gone.
fn over_a_source(
    command: &str,
    format: Format,
    output: Option<&Path>,
    sources: &[&[PathBuf]],
) -> Option<ExitCode> {
    let output = output?;
    // one that is not there yet is nobody's source
    let target = std::fs::canonicalize(output).ok()?;
    let is_it = |path: &Path| std::fs::canonicalize(path).is_ok_and(|it| it == target);
    let read = sources.iter().copied().flatten().any(|path| {
        (!path.is_dir() && is_it(path))
            || (path.is_dir()
                && sysml_semantics::model_files(path)
                    .iter()
                    .any(|file| is_it(file)))
    });
    read.then(|| {
        refuse(
            command,
            format,
            &format!(
                "{} is one of the files to read, and writing to it would leave nothing of what \
                 it says; give `-o` another",
                output.display()
            ),
        )
    })
}

/// Whether `path` is named as a project archive (KerML 10.3) is.
fn is_archive(path: &Path) -> bool {
    path.extension().is_some_and(|it| it == "kpar")
}

/// Load every path -- file or directory -- into `ws`, stopping at the
/// first one that cannot be read.
///
/// A directory with no model in it is refused rather than read as an empty
/// model: `sysml check modle/` would pass -- the library alone, resolved, and
/// "0 violation(s)" -- where `sysml corpus` of the same path fails, and a
/// mistyped path in a CI step would be a step that could not fail. And one
/// file named twice, `a.sysml ./a.sysml` or a directory and a file in it,
/// is read once: read twice, everything in it would be declared twice and
/// every count doubled, with nothing to say so.
fn load_paths(ws: &mut sysml_semantics::Workspace, paths: &[PathBuf]) -> Result<(), Unreadable> {
    let mut loaded: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for path in paths {
        let failed = |verb, error: String| Unreadable {
            path: path.display().to_string(),
            verb,
            error,
        };
        // A project archive (KerML 10.3) is its model interchange files,
        // each loaded as the file it is and named by where it sits in the
        // archive.
        if is_archive(path) {
            let bytes = std::fs::read(path).map_err(|err| failed("read", err.to_string()))?;
            let archive = sysml_cli::kpar::read(&bytes).map_err(|why| failed("read", why))?;
            let texts = archive.texts().map_err(|why| failed("load", why))?;
            for member in archive.in_json() {
                eprintln!(
                    "note: {}: `{member}` is a model in JSON, and only those in the textual \
                     notation are read here",
                    path.display()
                );
            }
            for (member, text) in texts {
                ws.add_file(format!("{}/{member}", path.display()), text);
            }
            continue;
        }
        let is_dir = path.is_dir();
        let files = if is_dir {
            let found = sysml_semantics::find_model_files(path)
                .map_err(|err| failed("load", err.to_string()))?;
            if found.is_empty() {
                return Err(failed(
                    "load",
                    "it holds no .sysml or .kerml file".to_string(),
                ));
            }
            found
        } else {
            vec![path.clone()]
        };
        for file in files {
            let same = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            if !loaded.insert(same) {
                continue;
            }
            let text = std::fs::read_to_string(&file).map_err(|err| match is_dir {
                // the error names the file, not just the directory asked
                // about: one unreadable file among hundreds is otherwise a
                // refusal with nothing to act on
                true => failed("load", format!("{}: {err}", file.display())),
                false => failed("read", err.to_string()),
            })?;
            ws.add_file(file.to_string_lossy(), &text);
        }
    }
    Ok(())
}

/// Give `ws` a standard library, unless it already has one.
///
/// Almost nothing resolves without it -- `part def Vehicle;` specializes
/// `Parts::Part`, every feature subsets `Base::things` -- so a tool that
/// cannot find one reports every name in every model as unresolved.
///
/// What is already loaded wins: `sysml check model/ path/to/sysml.library`
/// has named it as a plain path since before there was anything to fall
/// back on, and a second copy over it would make every name answer twice.
/// That is why this runs after the paths are loaded. Then
/// `SYSML_LIBRARY_PATH`, which a launcher with nowhere to put a flag sets
/// and the other two front ends read. Then the copy built in.
fn ensure_library(
    ws: &mut sysml_semantics::Workspace,
    without: bool,
) -> Result<Answered, Unreadable> {
    if without {
        return Ok(Answered::None);
    }
    if ws.has_standard_library() {
        return Ok(Answered::Given);
    }
    if let Some(path) = std::env::var_os("SYSML_LIBRARY_PATH") {
        let named = PathBuf::from(path);
        load_paths(ws, std::slice::from_ref(&named))?;
        return Ok(Answered::At(named.display().to_string()));
    }
    for (name, text) in sysml_stdlib::FILES {
        ws.add_file(*name, text);
    }
    Ok(Answered::BuiltIn)
}

/// Which standard library answered.
///
/// A program reading the JSON cannot tell otherwise, and what it decides
/// depends on it: without one every reference into the library reads as
/// unresolved and the specification's constraints are not put at all.
enum Answered {
    /// One of the paths the caller named was it.
    Given,
    /// `SYSML_LIBRARY_PATH` said where.
    At(String),
    /// The copy built into this binary.
    BuiltIn,
    /// None: `--no-library`.
    None,
}

impl Answered {
    fn json(&self) -> serde_json::Value {
        match self {
            Answered::Given => serde_json::json!("given"),
            Answered::At(path) => serde_json::json!(path),
            Answered::BuiltIn => serde_json::json!(format!("built in ({})", sysml_stdlib::RELEASE)),
            Answered::None => serde_json::Value::Null,
        }
    }
}

/// What the model implies for code, in no language in particular.
///
/// The library is loaded and resolved behind the model -- what a feature
/// bottoms out in is a question about it -- but only the model's own
/// definitions are planned.
fn plan(paths: &[PathBuf], format: Format, bare: bool, schema: bool) -> ExitCode {
    if schema {
        let schema =
            serde_json::to_string_pretty(&sysml_rust::plan::schema()).expect("a schema is JSON");
        outln!("{schema}");
        return ExitCode::SUCCESS;
    }
    let mut ws = sysml_semantics::Workspace::new();
    // Said in JSON as every other command says it: a program asking for
    // a plan of a path that is not there was handed an empty stdout.
    if let Err(unreadable) = load_paths(&mut ws, paths) {
        return unreadable.stop("plan", format);
    }
    let own: Vec<usize> = (0..ws.file_count()).collect();
    if let Err(unreadable) = ensure_library(&mut ws, bare) {
        return unreadable.stop("plan", format);
    }
    ws.resolve_all();
    let roots: Vec<sysml_model::ElementId> = own
        .iter()
        .flat_map(|&file| ws.file_roots(file).to_vec())
        .collect();
    let planned = sysml_rust::plan::of(&mut ws, &roots);
    match format {
        Format::Json => report(serde_json::to_value(&planned).expect("a built plan serializes")),
        Format::Text => {
            for definition in &planned.definitions {
                outln!(
                    "{} -- {} ({} feature(s))",
                    definition.of,
                    definition.shape,
                    definition.features.len()
                );
            }
            // Silence reads as "there is nothing here to write", which
            // is a wrong answer where the truth is that the files hold
            // no definition at all -- a package of imports, a model
            // whose declarations are all in the file next to it.
            if planned.definitions.is_empty() {
                outln!("no definitions: nothing here implies any code");
            }
        }
    }
    // A plan is only as good as the model behind it: a feature whose
    // type resolved to nothing is planned with no type at all. The plan
    // is still handed over -- somebody writing a model is entitled to
    // see what it implies so far -- and the exit code says not to build
    // from it yet.
    if !planned.checked.ok {
        if format == Format::Text {
            for broken in &planned.checked.syntax {
                eprintln!("does not parse: {broken}");
            }
            if !planned.checked.unresolved.is_empty() {
                eprintln!(
                    "warning: {} name(s) in this model resolve to nothing, so what they \
                     type is missing from the plan; `sysml check` says where they are",
                    planned.checked.unresolved.len()
                );
            }
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// How much of an export is a library's rather than the model's.
///
/// Only `--include-library` puts a library in the document, so this is
/// what somebody who asked for one gets told they got: the size of the
/// request is the other way to find out.
fn library_share(borrowed: usize) -> Option<String> {
    (borrowed > 0).then(|| format!("note: {borrowed} of them are the library's"))
}

/// The element a `--internal`/`--sequence` argument names, or a message
/// saying there is none. `own` is what the modeller asked to draw, as
/// against a library loaded behind it.
fn named(
    ws: &sysml_semantics::Workspace,
    own: &std::collections::HashSet<sysml_model::ElementId>,
    name: &str,
) -> Option<sysml_model::ElementId> {
    let mut found: Vec<_> = ws
        .named_elements()
        .filter(|(_, declared)| *declared == name)
        .map(|(id, _)| id)
        .collect();
    // a qualified name where a declared one finds nothing: `Vehicles::Car`
    // is how a modeller says which `Car` when the plain name will not,
    // `Vehicles::'Sports Car'` with the quotes the notation writes
    if found.is_empty() {
        found = ws
            .named_elements()
            .map(|(id, _)| id)
            .filter(|id| {
                let written = ws.qualified_name_written(*id);
                let last = written.strip_suffix(name);
                ws.qualified_name_of(*id) == name
                    || last == Some("")
                    || name.starts_with('\'') && last.is_some_and(|owner| owner.ends_with("::"))
            })
            .collect();
    }
    // the modeller's own files come first: a name they declared is the
    // one they meant, even where the library declares it too
    if found.iter().any(|id| own.contains(id)) {
        found.retain(|id| own.contains(id));
    }
    match found.as_slice() {
        [] => {
            eprintln!("error: no element named `{name}`");
            None
        }
        [one] => Some(*one),
        // drawing one of several without a word would answer about a
        // model the modeller did not mean to ask about
        [first, rest @ ..] => {
            eprintln!(
                "warning: `{name}` names {} elements; drawing {}; a qualified name says which",
                rest.len() + 1,
                ws.qualified_name_of(*first)
            );
            Some(*first)
        }
    }
}

/// Which drawing was asked for.
///
/// `--internal`, `--browser` and `--sequence` name one drawing between
/// them, and travelled as three arguments that could all be set at once
/// and meant nothing together.
enum View<'a> {
    /// The definitions and the relationships that run between them,
    /// which is what `diagram` draws when it is asked for nothing else.
    Definitions,
    /// The internal structure of one definition: the parts it is
    /// assembled from and the connections between them.
    Internal(&'a str),
    /// The membership hierarchy as an indented tree.
    Browser,
    /// The interaction one definition declares, as lifelines and the
    /// messages between them.
    Sequence(&'a str),
}

/// The skin `asked` names: one that ships, or a JSON file saying what
/// to paint the drawing in.
///
/// A name that is not one of the skins that ship is more likely a path
/// that is not there than a skin nobody wrote, so the two are told
/// apart by whether anything is at that path.
fn read_skin(asked: &str) -> Result<sysml_diagram::Skin, String> {
    if let Some(skin) = sysml_diagram::Skin::named(asked) {
        return Ok(skin);
    }
    let path = Path::new(asked);
    if !path.exists() {
        return Err(format!(
            "no skin `{asked}`, and no file at that path; the skins that ship are {}",
            sysml_diagram::Skin::NAMES.join(", ")
        ));
    }
    let text =
        std::fs::read_to_string(path).map_err(|why| format!("cannot read {asked}: {why}"))?;
    let said: serde_json::Value =
        serde_json::from_str(&text).map_err(|why| format!("{asked} is not JSON: {why}"))?;
    sysml_diagram::skin::read(&said).map_err(|why| format!("{asked}: {why}"))
}

/// The definition diagram of `roots`.
fn definitions(
    ws: &mut sysml_semantics::Workspace,
    roots: &[sysml_model::ElementId],
) -> sysml_diagram::Diagram {
    // what each import and each `expose` under the roots reaches is the
    // resolver's to say, and the drawing's to draw
    let imports: std::collections::HashMap<_, _> = roots
        .iter()
        .flat_map(|&root| ws.model().descendants(root))
        .filter(|&id| ws.model().kind(id).is_a(sysml_model::ElementKind::Import))
        .collect::<Vec<_>>()
        .into_iter()
        .filter_map(|id| Some((id, ws.import_of(id)?)))
        .collect();
    sysml_diagram::definition_diagram_with_imports(ws.model(), roots, &imports)
}

/// Say what a drawing leaves out: a line with an end that is not on the
/// canvas is nowhere in it.
fn say_what_is_not_drawn(drawing: &sysml_diagram::Diagram) {
    let mut missing: Vec<&String> = drawing.not_drawn.iter().collect();
    missing.sort();
    missing.dedup();
    for what in missing.iter().take(NAMED) {
        eprintln!("note: not drawn, since an end of it is not in this view: {what}");
    }
    if let Some(more @ 1..) = missing.len().checked_sub(NAMED) {
        eprintln!("note: and {more} more not drawn");
    }
}

/// How many of the things a drawing leaves out are named.
const NAMED: usize = 10;

fn diagram(
    paths: &[PathBuf],
    library: &[PathBuf],
    view: View<'_>,
    output: Option<&Path>,
    bare: bool,
    skin: sysml_diagram::Skin,
    format: Format,
) -> ExitCode {
    let mut ws = sysml_semantics::Workspace::new();
    if let Err(unreadable) = load_paths(&mut ws, paths) {
        return unreadable.stop("diagram", format);
    }
    // everything loaded so far is drawn; the library that follows only has
    // to be resolvable, so its definitions never become boxes
    let drawn = ws.file_count();
    if let Err(unreadable) =
        load_paths(&mut ws, library).and_then(|()| ensure_library(&mut ws, bare))
    {
        return unreadable.stop("diagram", format);
    }
    // only what is drawn, and what it reaches: a library is loaded so
    // that names resolve, not so that all of it is worked through
    let files: Vec<usize> = (0..drawn).collect();
    let stats = ws.resolve_reached(&files);
    // A drawing of a model that does not parse, or whose names resolve
    // to nothing, leaves out what the parser guessed past and draws a
    // feature with no type as one that has none -- and nothing on the
    // page says so. It is still drawn, as `plan` still plans, since the
    // person writing the model is entitled to see it so far; what is
    // wrong is said, and the exit code says not to take it as the model.
    let mut broken = Vec::new();
    for file in files
        .iter()
        .copied()
        .filter(|&file| !ws.file_parse(file).ok())
    {
        eprintln!(
            "warning: {} does not parse, so what is drawn of it is a guess; `sysml parse` says where",
            ws.file_name(file)
        );
        broken.push(ws.file_name(file).to_string());
    }
    if stats.unresolved > 0 {
        eprintln!(
            "warning: {} name(s) in this model resolve to nothing, so what they type or \
             relate is missing from the drawing; `sysml check` says where they are",
            stats.unresolved
        );
    }
    // drawn to a file, there is nothing on stdout for a program to read;
    // drawn to stdout, the drawing is what is there
    let done = |drawn: Result<(), ExitCode>| match drawn {
        Err(refused) => refused,
        Ok(()) if broken.is_empty() && stats.unresolved == 0 => ExitCode::SUCCESS,
        Ok(()) if output.is_none() => ExitCode::FAILURE,
        Ok(()) => fell_short(
            "diagram",
            format,
            serde_json::json!({ "broken": broken, "unresolved": stats.unresolved }),
        ),
    };
    let roots: Vec<_> = (0..drawn)
        .flat_map(|file| ws.file_roots(file).to_vec())
        .collect();
    // what was asked for, as against what was loaded to resolve against
    let own: std::collections::HashSet<_> = roots
        .iter()
        .flat_map(|&root| std::iter::once(root).chain(ws.model().descendants(root)))
        .collect();
    if let View::Browser = view {
        let view = sysml_diagram::browser_view(ws.model(), &roots);
        if view.rows.is_empty() {
            return refuse("diagram", format, "nothing to draw");
        }
        let svg = sysml_diagram::render_browser(
            &view,
            &sysml_diagram::Style {
                skin: skin.clone(),
                ..Default::default()
            },
        );
        return done(emit(
            "diagram",
            format,
            &svg,
            output,
            &format!("{} row(s)", view.rows.len()),
        ));
    }
    if let View::Sequence(name) = view {
        let Some(target) = named(&ws, &own, name) else {
            return no_such("diagram", format, name);
        };
        let view = sysml_diagram::sequence_view(ws.model(), target);
        if view.lifelines.is_empty() {
            let why = format!("`{name}` declares no interaction to draw");
            return refuse("diagram", format, &why);
        }
        let svg = sysml_diagram::render_sequence(
            &view,
            &sysml_diagram::Style {
                skin: skin.clone(),
                ..Default::default()
            },
        );
        return done(emit(
            "diagram",
            format,
            &svg,
            output,
            &format!(
                "{} lifeline(s) and {} message(s)",
                view.lifelines.len(),
                view.moments.len()
            ),
        ));
    }
    let diagram = match view {
        View::Internal(name) => {
            let Some(target) = named(&ws, &own, name) else {
                return no_such("diagram", format, name);
            };
            sysml_diagram::interconnection_diagram(ws.model(), target)
        }
        _ => definitions(&mut ws, &roots),
    };
    if diagram.nodes.is_empty() {
        return refuse("diagram", format, "nothing to draw");
    }
    say_what_is_not_drawn(&diagram);
    let style = sysml_diagram::Style {
        skin,
        ..Default::default()
    };
    let svg = sysml_diagram::render(&diagram, &style);
    let count = |relation| {
        diagram
            .edges
            .iter()
            .filter(|edge| edge.relation == relation)
            .count()
    };
    use sysml_diagram::Relation;
    let summary = format!(
        "{} box(es), {} specialization(s), {} composition(s), {} reference(s), \
         {} subsetting(s), {} typing(s), {} connection(s), {} flow(s), {} allocation(s), \
         {} transition(s), {} dependency(ies) and {} satisfaction(s)",
        diagram.nodes.len(),
        count(Relation::Specialization),
        // a portion is a composite membership the standard draws with a
        // marker of its own
        count(Relation::Composition) + count(Relation::Portion),
        count(Relation::Reference),
        count(Relation::Subsetting)
            + count(Relation::Redefinition)
            + count(Relation::ReferenceSubsetting),
        // a usage drawn beside the definition it is typed by
        count(Relation::Definition),
        // an interface and a binding are connections too -- what each is,
        // the drawing says on the line
        count(Relation::Connection) + count(Relation::Interface) + count(Relation::Binding),
        count(Relation::Flow) + count(Relation::SuccessionFlow) + count(Relation::Message),
        count(Relation::Allocation),
        // a succession between states is drawn as its own figure and is
        // a succession all the same
        count(Relation::Transition)
            + count(Relation::Succession)
            + count(Relation::StateSuccession),
        // the keyworded lines: what a definition answers for, and what
        // one element depends on another for
        count(Relation::Dependency)
            + count(Relation::Client)
            + count(Relation::Assert)
            + count(Relation::Assume)
            + count(Relation::Require)
            + count(Relation::Perform)
            + count(Relation::Exhibit)
            + count(Relation::Verify)
            + count(Relation::Frame)
            + count(Relation::Include)
            + count(Relation::Event)
            + count(Relation::Import)
            + count(Relation::Expose)
            + count(Relation::Annotation),
        count(Relation::Satisfy),
    );
    done(emit("diagram", format, &svg, output, &summary))
}

/// Write a rendered view to `output`, or to stdout when there is none.
fn rustgen(
    paths: &[PathBuf],
    library: &[PathBuf],
    output: Option<&Path>,
    bare: bool,
    format: Format,
) -> ExitCode {
    if let Some(refused) = over_a_source("rustgen", format, output, &[paths, library]) {
        return refused;
    }
    let mut ws = sysml_semantics::Workspace::new();
    if let Err(unreadable) = load_paths(&mut ws, paths) {
        return unreadable.stop("rustgen", format);
    }
    // generation covers what was named; the library only resolves
    let own = ws.file_count();
    if let Err(unreadable) =
        load_paths(&mut ws, library).and_then(|()| ensure_library(&mut ws, bare))
    {
        return unreadable.stop("rustgen", format);
    }
    // what is generated is what was named, and what that reaches; the
    // rest of a library is loaded so names resolve, not to be worked
    // through
    let files: Vec<usize> = (0..own).collect();
    // what a file that does not parse declares is what the parser
    // guessed at, and the code would be generated from the guess: the
    // `codegen` of every other language refuses it the same way
    let broken: Vec<usize> = files
        .iter()
        .copied()
        .filter(|&file| !ws.file_parse(file).ok())
        .collect();
    if !broken.is_empty() {
        let mut names = Vec::new();
        for file in broken {
            names.push(ws.file_name(file));
            eprintln!(
                "error: {} does not parse; `sysml parse` says where",
                ws.file_name(file)
            );
        }
        let found = serde_json::json!({ "broken": names });
        return fell_short("rustgen", format, found);
    }
    let stats = ws.resolve_reached(&files);
    if stats.unresolved > 0 {
        // generated code would silently miss whatever did not resolve
        let mut names = Vec::new();
        for missing in ws.unresolved() {
            names.push(serde_json::json!({
                "name": missing.name,
                "path": ws.file_name(missing.file),
            }));
            eprintln!(
                "error: unresolved `{}` in {}",
                missing.name,
                ws.file_name(missing.file)
            );
        }
        let found = serde_json::json!({ "unresolved": names });
        return fell_short("rustgen", format, found);
    }
    let roots: Vec<_> = (0..own)
        .flat_map(|file| ws.file_roots(file).to_vec())
        .collect();
    match sysml_rust::generate(ws.model(), &roots) {
        Ok(generated) => {
            let rust = generated.rust;
            // counted by the lines that declare them: a `doc` in the
            // model becomes a `///` line, and counting substrings read
            // whatever it happened to say as another declaration
            let structs = rust
                .lines()
                .filter(|l| l.starts_with("pub struct "))
                .count();
            let methods = rust
                .lines()
                .filter(|l| l.starts_with("    pub fn ") || l.starts_with("    pub async fn "))
                .count();
            // What the model left open is the part a person still owes,
            // and a count of it belongs with the count of what was
            // written rather than only in comments inside the file.
            let open = generated.open.len();
            emitted(
                "rustgen",
                format,
                &rust,
                output,
                &format!("{structs} struct(s), {methods} method(s) and {open} thing(s) left open"),
            )
        }
        Err(err) => refuse("rustgen", format, &err.to_string()),
    }
}

/// Read a standard interchange document back into a model.
///
/// `export` writes one and `sysml api` fetches one, and this reads either
/// back: `sysml_interchange::from_json` is round-trip tested over the
/// whole standard library, and without this it would be reachable from no
/// front end at all. A document that comes off a model server needs
/// somewhere to go.
///
/// What it can then do with the model is bounded by what a model on its
/// own is enough for. Counting it is; drawing it is, read again from the
/// notation it would be written as ([`redrawn`]). Checking the
/// specification's constraints is not: that wants a workspace, which is
/// files, and this document is not files.
fn import(
    path: &Path,
    diagram: Option<&Path>,
    notation: Option<&Path>,
    skin: sysml_diagram::Skin,
    format: Format,
    bare: bool,
) -> ExitCode {
    use sysml_interchange::ImportError;
    // The bytes, and never the whole document as `serde_json::Value`: the
    // library's is huge as text and larger built, for a model that is
    // much smaller. `read_json` parses one element at a time.
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => return Unreadable::refuse(path, err, "import", format),
    };
    // a project archive is its model interchange files, read as the one
    // document they are parts of
    let bytes = match is_archive(path) {
        false => bytes,
        true => match sysml_cli::kpar::read(&bytes).and_then(|archive| archive.document()) {
            Ok(document) => document,
            Err(why) => return refuse_import(path, &why, format),
        },
    };
    let mut library = sysml_semantics::Workspace::new();
    let read = match sysml_cli::exchange::read_document(&bytes, &library, None) {
        // A document `export` wrote without `--include-library` names the
        // library elements its model specializes and does not carry them:
        // every definition implicitly specializes one. Those are elements
        // of the project every model uses, under the `@id`s KerML 9.1
        // makes normative, so the library this tool holds says what each
        // one is -- whichever tool wrote the document.
        Err(ImportError::UnknownReference(_)) if !bare => {
            if let Err(unreadable) = ensure_library(&mut library, false) {
                return unreadable.stop("import", format);
            }
            library.resolve_all();
            library.materialize_implied();
            let published = sysml_cli::exchange::published(&mut library);
            sysml_cli::exchange::read_document(&bytes, &library, Some(&published))
        }
        read => read,
    };
    let sysml_cli::exchange::Document {
        model,
        roots,
        objects,
        outside,
        library: referred,
    } = match read {
        Ok(read) => read,
        // What is left is an `@id` neither the document nor the library
        // declares: an element of another file of the same project, or a
        // page of a model server's elements, whose neighbours are simply
        // not in the page.
        Err(ImportError::UnknownReference(id)) => {
            return refuse_import(
                path,
                &format!(
                    "it names element {id} and does not carry it, and the \
                     standard library declares nothing under that @id \
                     either, so this is part of a model rather than one \
                     whole. Export every file of the project together"
                ),
                format,
            )
        }
        Err(why) => return refuse_import(path, &why.to_string(), format),
    };
    if let Some(output) = notation {
        return import_as_notation(path, output, &model, &roots, &outside, format);
    }
    if let Some(output) = diagram {
        let drawing = match redrawn(&model, &roots, &outside, bare) {
            Ok(Some(drawing)) => drawing,
            Ok(None) => {
                eprintln!(
                    "warning: this document does not read as SysML written out would, so it \
                     is drawn from its elements as they are stored, and some lines and \
                     labels may be missing"
                );
                sysml_diagram::definition_diagram(&model, &roots)
            }
            Err(unreadable) => return unreadable.stop("import", format),
        };
        if drawing.nodes.is_empty() {
            eprintln!("error: nothing to draw");
            return ExitCode::FAILURE;
        }
        say_what_is_not_drawn(&drawing);
        let style = sysml_diagram::Style {
            skin,
            ..Default::default()
        };
        let svg = sysml_diagram::render(&drawing, &style);
        return emitted(
            "import",
            format,
            &svg,
            Some(output),
            &format!(
                "{} box(es) and {} line(s)",
                drawing.nodes.len(),
                drawing.edges.len()
            ),
        );
    }
    // what stands in for a library element the document only names is no
    // element of the document
    let mut counts: std::collections::BTreeMap<&'static str, usize> = Default::default();
    for id in model.ids().filter(|id| !outside.contains_key(id)) {
        *counts.entry(model.kind(id).name()).or_default() += 1;
    }
    let elements: usize = counts.values().sum();
    if format == Format::Json {
        report(serde_json::json!({
            "command": "import",
            "ok": true,
            "read": path.display().to_string(),
            "objects": objects,
            "elements": elements,
            "roots": roots.len(),
            "library_references": referred.len(),
            "counts": counts,
        }));
    } else {
        let mut rows: Vec<_> = counts.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        for (kind, n) in rows {
            outln!("{n:6}  {kind}");
        }
        // The document holds more objects than the model holds elements:
        // a membership that only carries ownership is an object there and
        // an edge here, which is what `export` counted on the way out.
        outln!(
            "{elements:6}  total elements, {} owned by nothing, from {objects} object(s)",
            roots.len()
        );
        if !referred.is_empty() {
            outln!(
                "{:6}  library element(s) referred to and not carried",
                referred.len()
            );
        }
    }
    ExitCode::SUCCESS
}

/// The drawing of a model read from a document: what its notation would be
/// drawn as. A document keeps a model some other way than the notation is
/// read into -- the text of an expression, the end a succession leaves
/// unsaid, what the language implies -- and the drawing is made for the
/// notation.
///
/// `None` where the notation does not say what the document does: one
/// that carries the standard library, which would be declared twice over,
/// or whose notation does not read back.
fn redrawn(
    model: &sysml_model::Model,
    roots: &[sysml_model::ElementId],
    outside: &std::collections::HashMap<sysml_model::ElementId, String>,
    bare: bool,
) -> Result<Option<sysml_diagram::Diagram>, Unreadable> {
    if model.ids().any(|id| model.flag(id, "isStandard")) {
        return Ok(None);
    }
    let written = sysml_cli::textual::write(model, roots, outside);
    let mut ws = sysml_semantics::Workspace::new();
    let name = if written.kerml {
        "document.kerml"
    } else {
        "document.sysml"
    };
    let file = ws.add_file(name, &written.sysml);
    ensure_library(&mut ws, bare)?;
    let stats = ws.resolve_reached(&[file]);
    if !ws.file_parse(file).ok() {
        return Ok(None);
    }
    if stats.unresolved > 0 {
        eprintln!(
            "warning: {} name(s) in this document resolve to nothing once it is written as \
             SysML, so what they type or relate is missing from the drawing; \
             `sysml import -o` writes it out for `sysml check` to say where",
            stats.unresolved
        );
    }
    for (kind, within) in &written.unwritten {
        eprintln!("note: a {kind} in {within} is not drawn: the notation has no way to say it");
    }
    let roots = ws.file_roots(file).to_vec();
    Ok(Some(definitions(&mut ws, &roots)))
}

/// The document as the textual notation, which is the other format KerML
/// 10.2 interchanges a model in.
///
/// "Models ... prepared by a means other than using the KerML textual
/// concrete syntax, may not be fully serializable into the standard
/// textual notation. In this case, a tool may either not export such model
/// at all using the textual notation, or export the model as closely as
/// possible, informing the user of any changes from the original model."
/// This does the second: what could not be written is marked in the text
/// where it would have stood and listed here.
fn import_as_notation(
    path: &Path,
    output: &Path,
    model: &sysml_model::Model,
    roots: &[sysml_model::ElementId],
    outside: &std::collections::HashMap<sysml_model::ElementId, String>,
    format: Format,
) -> ExitCode {
    let written = sysml_cli::textual::write(model, roots, outside);
    if output == Path::new("-") {
        out!("{}", written.sysml);
    } else if let Err(err) = std::fs::write(output, &written.sysml) {
        eprintln!("error: cannot write {}: {err}", output.display());
        return ExitCode::FAILURE;
    }
    let unwritten: Vec<serde_json::Value> = written
        .unwritten
        .iter()
        .map(|(kind, within)| serde_json::json!({ "kind": kind, "in": within }))
        .collect();
    if format == Format::Json && output != Path::new("-") {
        report(serde_json::json!({
            "command": "import",
            "ok": true,
            "read": path.display().to_string(),
            "wrote": output.display().to_string(),
            "dialect": if written.kerml { "kerml" } else { "sysml" },
            "unwritten": unwritten,
        }));
    } else {
        for (kind, within) in &written.unwritten {
            eprintln!(
                "note: a {kind} in {within} is not written: the notation has no way to say it here"
            );
        }
        if output != Path::new("-") {
            eprintln!(
                "wrote {} as {} to {}",
                path.display(),
                if written.kerml { "KerML" } else { "SysML" },
                output.display()
            );
        }
    }
    ExitCode::SUCCESS
}

/// A document that will not read, said the way every other refusal here
/// is said: the path, one sentence, and the same shape under `--format
/// json` that `Unreadable` writes for a file that will not open.
fn refuse_import(path: &Path, why: &str, format: Format) -> ExitCode {
    match format {
        Format::Json => report(serde_json::json!({
            "command": "import",
            "ok": false,
            "unreadable": [{ "path": path.display().to_string(), "error": why }],
        })),
        Format::Text => eprintln!("error: {}: {why}", path.display()),
    }
    ExitCode::FAILURE
}

fn import_rust(
    json: &Path,
    package: Option<&str>,
    surface: bool,
    output: Option<&Path>,
    format: Format,
) -> ExitCode {
    let source = [json.to_path_buf()];
    if let Some(refused) = over_a_source("import-rust", format, output, &[&source]) {
        return refused;
    }
    let text = match std::fs::read_to_string(json) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("error: cannot read {}: {err}", json.display());
            return ExitCode::FAILURE;
        }
    };
    let read = match sysml_rust::rustdoc_to_surface(&text) {
        Ok(read) => read,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if surface {
        // the JSON `import-code` reads: what an importer for another
        // language writes, shown for a real crate
        let json = serde_json::to_string_pretty(&read).expect("a surface is JSON");
        let skipped = read.skipped.len();
        return emitted(
            "import-rust",
            format,
            &format!("{json}\n"),
            output,
            &format!(
                "{} item(s), {skipped} not imported",
                read.items.len() + read.scalars.len()
            ),
        );
    }
    let imported = sysml_rust::surface::to_sysml(&read, package);
    emitted(
        "import-rust",
        format,
        &imported.sysml,
        output,
        &imported_summary(&imported),
    )
}

/// What a person checks an import by: how many definitions it wrote,
/// and how many items it could not.
fn imported_summary(imported: &sysml_rust::surface::Imported) -> String {
    // counted off the tree, not the text: a `doc` that happens to say
    // "def" between two spaces is not a definition
    let written = sysml_syntax::parse(&imported.sysml);
    let definitions = written
        .syntax()
        .descendants()
        .filter(|node| node.kind() == sysml_syntax::SyntaxKind::DEFINITION)
        .count();
    // and what had no shape is what is left to model by hand
    let skipped = imported.skipped.len();
    format!("{definitions} definition(s), {skipped} item(s) not imported")
}

/// Code in any language, as a package: from a surface, or from the
/// importer that writes one.
///
/// Doxygen reads a language it has never heard of through a filter --
/// a program that writes what Doxygen already reads -- and this is the
/// same arrangement. The importer is found the way `cargo` and `git`
/// find theirs, by name on `PATH`, and it may write the surface JSON or
/// SysML itself. What comes back is checked before it is written out,
/// whichever it wrote: a name that resolves to nothing in a package
/// somebody else's tool wrote is exactly what this toolchain is for
/// catching, and an importer that gets it wrong is told so here rather
/// than by the first model that imports the package.
fn import_code(
    inputs: &[PathBuf],
    lang: Option<&str>,
    via: Option<&str>,
    package: Option<&str>,
    output: Option<&Path>,
    bare: bool,
    format: Format,
) -> ExitCode {
    if let Some(refused) = over_a_source("import-code", format, output, &[inputs]) {
        return refused;
    }
    let text = match surface_text(inputs, lang, via) {
        Ok(text) => text,
        Err(why) => {
            eprintln!("error: {why}");
            return ExitCode::FAILURE;
        }
    };
    // JSON is a surface; anything else is taken for the SysML an
    // importer chose to write itself, and checked the same way
    let imported = if text.trim_start().starts_with('{') {
        match sysml_rust::surface::read(&text) {
            Ok(surface) => sysml_rust::surface::to_sysml(&surface, package),
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        if package.is_some() {
            eprintln!(
                "error: --package names the package a surface is written as, and this \
                 importer wrote SysML itself; the name is in what it wrote"
            );
            return ExitCode::FAILURE;
        }
        sysml_rust::surface::Imported {
            sysml: text,
            skipped: Vec::new(),
        }
    };

    let mut ws = sysml_semantics::Workspace::new();
    let file = ws.add_file("imported.sysml", &imported.sysml);
    if let Err(unreadable) = ensure_library(&mut ws, bare) {
        unreadable.say();
        return ExitCode::FAILURE;
    }
    let mut wrong = 0;
    let syntax = ws.findings(&[file]).syntax;
    for finding in &syntax {
        let (line, column) = sysml_syntax::line_col(&imported.sysml, finding.range.start().into());
        eprintln!(
            "error: {} at {line}:{column} of what was written",
            finding.what
        );
        wrong += 1;
    }
    // nothing to resolve in a text that did not parse
    if syntax.is_empty() {
        ws.resolve_files(&[file]);
        for finding in &ws.findings(&[file]).names {
            let (line, column) =
                sysml_syntax::line_col(&imported.sysml, finding.range.start().into());
            eprintln!(
                "error: `{}` resolves to nothing at {line}:{column} of what was written",
                finding.what
            );
            wrong += 1;
        }
    }
    // written out regardless, so that what is wrong can be looked at;
    // the exit code says it is wrong
    let wrote = emitted(
        "import-code",
        format,
        &imported.sysml,
        output,
        &imported_summary(&imported),
    );
    if wrong > 0 {
        eprintln!("error: {wrong} finding(s) in what the importer wrote");
        return ExitCode::FAILURE;
    }
    wrote
}

/// The text `import-code` reads: a surface file, or what the importer
/// for the inputs' language writes when run on them.
fn surface_text(
    inputs: &[PathBuf],
    lang: Option<&str>,
    via: Option<&str>,
) -> Result<String, String> {
    let command: Vec<String> = match (via, lang) {
        (Some(via), _) => shell_words(via)?,
        (None, Some(lang)) => vec![format!("sysml-import-{lang}")],
        (None, None) => {
            // named after the extension, the way Doxygen maps a filter
            // to one: `sysml-import-py` reads `.py`
            let extension = |path: &PathBuf| {
                path.extension()
                    .and_then(|it| it.to_str())
                    .unwrap_or_default()
                    .to_string()
            };
            let first = inputs.first().map(extension).unwrap_or_default();
            if inputs.iter().any(|path| extension(path) != first) {
                return Err(
                    "the inputs have different extensions; say which importer reads \
                            them with --lang or --via"
                        .to_string(),
                );
            }
            if first == "json" {
                let [path] = inputs else {
                    return Err(
                        "a package is written from one surface; give one JSON file, \
                                or the source files an importer reads"
                            .to_string(),
                    );
                };
                return std::fs::read_to_string(path)
                    .map_err(|err| format!("cannot read {}: {err}", path.display()));
            }
            if first.is_empty() {
                return Err(
                    "the inputs have no extension to name an importer by; say which \
                            reads them with --lang or --via"
                        .to_string(),
                );
            }
            vec![format!("sysml-import-{first}")]
        }
    };
    run_tool(&command, inputs, None)
}

/// A `--via` command, split the way a shell would split it, so that a
/// path with a space in it can be quoted.
fn shell_words(via: &str) -> Result<Vec<String>, String> {
    shlex::split(via).ok_or_else(|| {
        format!("--via cannot be read as a command: `{via}` has a quote that never closes")
    })
}

/// Run an importer or a generator: the command, then the inputs as its
/// arguments, with `fed` on its standard input where there is something
/// to feed it. What it writes is the answer; what it says on standard
/// error is said here too.
fn run_tool(command: &[String], inputs: &[PathBuf], fed: Option<String>) -> Result<String, String> {
    use std::io::Write as _;
    use std::process::Stdio;
    let Some((program, arguments)) = command.split_first() else {
        return Err("--via names no command".to_string());
    };
    let cannot_run = |err: std::io::Error| format!("cannot run `{program}`: {err}");
    let mut child = std::process::Command::new(program)
        .args(arguments)
        .args(inputs)
        .stdin(if fed.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(cannot_run)?;
    // Fed from a thread of its own. A generator that starts answering
    // before it has read the whole plan fills its end of the pipe while
    // this end is still writing, and the two wait on each other.
    let feeding = fed.map(|text| {
        let mut pipe = child.stdin.take().expect("asked for a pipe");
        std::thread::spawn(move || pipe.write_all(text.as_bytes()))
    });
    let ran = child.wait_with_output().map_err(cannot_run)?;
    // what closed the pipe early was the tool, and its exit says so
    let _ = feeding.map(|thread| thread.join());
    eprint!("{}", String::from_utf8_lossy(&ran.stderr));
    if !ran.status.success() {
        return Err(format!("`{program}` failed ({})", ran.status));
    }
    String::from_utf8(ran.stdout)
        .map_err(|_| format!("`{program}` wrote something that is not text"))
}

/// Code in any language, from the generator for it.
///
/// What does not resolve is refused before any generator runs, since
/// code generated from it would quietly leave out whatever the model
/// misspelt -- the same refusal `rustgen` makes. What the model left
/// open is the generator's to say, in whatever way its language has.
fn codegen(
    paths: &[PathBuf],
    library: &[PathBuf],
    lang: Option<&str>,
    via: Option<&str>,
    output: Option<&Path>,
    bare: bool,
    format: Format,
) -> ExitCode {
    if lang == Some("rust") {
        return rustgen(paths, library, output, bare, format);
    }
    if let Some(refused) = over_a_source("codegen", format, output, &[paths, library]) {
        return refused;
    }
    let mut ws = sysml_semantics::Workspace::new();
    if let Err(unreadable) = load_paths(&mut ws, paths) {
        return unreadable.stop("codegen", format);
    }
    // generation covers what was named; the library only resolves
    let own = ws.file_count();
    if let Err(unreadable) =
        load_paths(&mut ws, library).and_then(|()| ensure_library(&mut ws, bare))
    {
        return unreadable.stop("codegen", format);
    }
    ws.resolve_all();
    let roots: Vec<sysml_model::ElementId> = (0..own)
        .flat_map(|file| ws.file_roots(file).to_vec())
        .collect();
    let planned = sysml_rust::plan::of(&mut ws, &roots);
    if !planned.checked.ok {
        for broken in &planned.checked.syntax {
            eprintln!("error: does not parse: {broken}");
        }
        for name in &planned.checked.unresolved {
            eprintln!("error: unresolved `{name}`");
        }
        eprintln!(
            "error: the model does not resolve, so code generated from it would quietly leave \
             things out; `sysml check` says where"
        );
        let found = serde_json::json!({
            "broken": planned.checked.syntax,
            "unresolved": planned.checked.unresolved,
        });
        return fell_short("codegen", format, found);
    }
    let plan = serde_json::to_string(&planned).expect("a built plan serializes");
    let command = match via {
        Some(via) => shell_words(via),
        None => Ok(vec![format!("sysml-gen-{}", lang.unwrap_or_default())]),
    };
    let code = match command.and_then(|command| run_tool(&command, &[], Some(plan))) {
        Ok(code) => code,
        Err(why) => return refuse("codegen", format, &why),
    };
    emitted(
        "codegen",
        format,
        &code,
        output,
        &format!(
            "{} line(s) from {} definition(s)",
            code.lines().count(),
            planned.definitions.len()
        ),
    )
}

/// Text to a file, with a word on stderr about it, or to stdout. What
/// comes back where it could not be is the exit code, the reason said.
fn emit(
    command: &str,
    format: Format,
    text: &str,
    output: Option<&Path>,
    summary: &str,
) -> Result<(), ExitCode> {
    let Some(path) = output else {
        written(text);
        return Ok(());
    };
    if let Err(err) = std::fs::write(path, text) {
        let why = format!("cannot write {}: {err}", path.display());
        return Err(refuse(command, format, &why));
    }
    eprintln!("wrote {summary} to {}", path.display());
    Ok(())
}

/// [`emit`], as the last thing a command does.
fn emitted(
    command: &str,
    format: Format,
    text: &str,
    output: Option<&Path>,
    summary: &str,
) -> ExitCode {
    match emit(command, format, text, output, summary) {
        Ok(()) => ExitCode::SUCCESS,
        Err(refused) => refused,
    }
}

/// That no element answers to `name`, which [`named`] has said.
fn no_such(command: &str, format: Format, name: &str) -> ExitCode {
    let found = serde_json::json!({ "error": format!("no element named `{name}`") });
    fell_short(command, format, found)
}

fn check(paths: &[PathBuf], show: usize, format: Format, bare: bool) -> ExitCode {
    let mut ws = sysml_semantics::Workspace::new();
    // `check` has always taken the library as one of its paths --
    // `sysml check model/ sysml.library` -- so what it was handed is
    // loaded first and `ensure_library` only fills a gap.
    let loaded = load_paths(&mut ws, paths);
    // What was asked about is what was handed over; the library that
    // follows is what it is resolved against. The constraints are put to
    // the former alone: the library satisfies them, a test says so every
    // run, and putting them to every element of the library again would
    // be most of what `check` costs.
    let own: Vec<usize> = (0..ws.file_count()).collect();
    let library = match loaded.and_then(|()| ensure_library(&mut ws, bare)) {
        Ok(answered) => answered,
        Err(unreadable) => {
            unreadable.say();
            if format == Format::Json {
                report(serde_json::json!({
                    "command": "check",
                    "ok": false,
                    "unreadable": [unreadable.json()],
                }));
            }
            return ExitCode::FAILURE;
        }
    };
    // A file that does not parse has no names to resolve, so resolution
    // finds nothing wrong with it and this would answer `ok`. Anyone
    // running only `check` -- which is most of the reason it exists --
    // would be told a broken model was fine. Syntax comes first, as it
    // does in the MCP server's tool of the same name.
    let syntax = ws.findings(&own).syntax;
    let texts = held_texts(&ws, &syntax);
    let mut broken = Vec::new();
    for finding in &syntax {
        let name = ws.file_name(finding.file);
        let text = &texts[&finding.file];
        if format == Format::Text {
            say(&Said {
                severity: Severity::Error,
                title: finding.what.clone(),
                id: None,
                path: name,
                text,
                span: span(finding.range),
                label: None,
                helps: Vec::new(),
            });
        }
        broken.push(sysml_cli::at(
            text,
            finding.range,
            serde_json::json!({ "path": name, "message": finding.what }),
        ));
    }
    if !broken.is_empty() {
        if format == Format::Json {
            report(serde_json::json!({
                "command": "check",
                "ok": false,
                "unreadable": [],
                "elements": ws.model().len(),
                "parse_errors": broken,
            }));
        }
        return ExitCode::FAILURE;
    }

    // The library first and the files asked about on it, the way both
    // servers stand their documents on a library resolved once. Resolving
    // everything in one pass counted the library's references in with the
    // model's: a library from `SYSML_LIBRARY_PATH` with one name missing
    // would fail the check of a file whose every name resolved, with "1/2
    // resolved", an empty list of what did not, and nothing said about
    // where the other one was. The counts, the list and the exit status
    // are all about the same files; what the library lacks is said in
    // a sentence of its own, and `sysml check` of the library is what
    // lists it.
    let beneath: Vec<usize> = (own.len()..ws.file_count()).collect();
    let underneath = ws.resolve_files(&beneath);
    let stats = ws.resolve_files(&own);
    let total = stats.resolved + stats.unresolved;
    if underneath.unresolved > 0 && format == Format::Text {
        eprintln!(
            "note: {} reference(s) in the library ({}) resolve to nothing; \
             they are not counted here, and `sysml check` of the library lists them",
            underneath.unresolved,
            library.json().as_str().unwrap_or("none"),
        );
    }
    // rounded down, so that a model with a name missing never reads as
    // 100.0% -- one in seventeen thousand came out as exactly that
    let rate = if total == 0 {
        100.0
    } else {
        (1000.0 * stats.resolved as f64 / total as f64).floor() / 10.0
    };
    // `--show` trims a list a person reads; a program is given all of
    // them, since it is the list it works from
    let limit = if show == 0 || format == Format::Json {
        usize::MAX
    } else {
        show
    };
    // the names are asked for after resolving, the syntax before it:
    // there is nothing to resolve in a file that did not parse
    let diagnosed = ws.diagnose(&own);
    let found = &diagnosed.found;
    let names = &found.names;
    let shown = &names[..limit.min(names.len())];
    let texts = held_texts(&ws, shown);
    // What each of them might have meant: a right name nothing brought into
    // scope, or a wrong one with a right name beside it -- two mistakes that
    // resolution reports identically. Asked for all at once, because the walk
    // over every declared name is what costs.
    let missed: Vec<String> = shown.iter().map(|u| u.what.clone()).collect();
    let might = ws.suggestions(&missed);
    let mut unresolved = Vec::new();
    for (u, meant) in shown.iter().zip(&might) {
        let file = ws.file_name(u.file);
        let text = &texts[&u.file];
        match format {
            Format::Text => say(&Said {
                severity: Severity::Error,
                title: format!("`{}` resolves to nothing", u.what),
                id: None,
                path: file,
                text,
                span: span(u.range),
                label: None,
                // a name that reaches the wrong kind of thing is no
                // missing import and no misspelling
                helps: match ws.wrong_kind_at(u.file, u.range) {
                    Some(why) => vec![why],
                    None => helps(meant),
                },
            }),
            Format::Json => {
                let mut entry = sysml_cli::at(
                    text,
                    u.range,
                    serde_json::json!({ "path": file, "name": u.what.clone() }),
                );
                if !meant.elsewhere.is_empty() {
                    entry["declared_as"] = serde_json::json!(meant.elsewhere);
                }
                if !meant.near.is_empty() {
                    entry["did_you_mean"] = serde_json::json!(meant.near);
                }
                unresolved.push(entry);
            }
        }
    }
    // What the specification requires, over and above every name resolving: a
    // model that resolves can still be one the standard rejects. Whether it
    // was worth asking -- constraints come after names, as names come after
    // syntax, and they are written against the library besides -- is
    // `diagnose`'s to decide, so the three front ends cannot drift apart.
    //
    // `unevaluated` are the constraints this toolchain cannot run, which
    // says something about the toolchain and nothing about the model --
    // and what a reader of "0 violation(s)" has to know, so the text
    // report counts them and the JSON names them.
    let checked = &diagnosed.rules;
    // A zero read out of a model nothing was asked of is a clean bill
    // the check never gave, so the text report leaves the sentence out
    // rather than printing one.
    let askable = diagnosed.asked;
    // Every element a constraint is asked of is under one of the files
    // that were loaded, so it has somewhere to be shown. The one element
    // of a workspace that is under no file is its root, which no
    // constraint is about.
    let placed: Vec<(
        (usize, sysml_syntax::TextRange),
        &sysml_semantics::rules::Violation,
    )> = checked
        .violations
        .iter()
        .map(|violation| {
            (
                ws.element_place(violation.element).unwrap_or_default(),
                violation,
            )
        })
        .collect();
    // where the other element a violation is about is declared: the first
    // of two declarations of one name, said beside the second
    let also: Vec<Option<(usize, sysml_syntax::TextRange)>> = placed
        .iter()
        .map(|(_, violation)| violation.also.and_then(|it| ws.element_place(it)))
        .collect();
    let violated = texts_of(
        &ws,
        placed
            .iter()
            .map(|((file, _), _)| *file)
            .chain(also.iter().flatten().map(|(file, _)| *file)),
    );
    let mut violations = Vec::new();
    for (((file, range), violation), also) in placed.iter().zip(&also) {
        let named = ws.qualified_name_written(violation.element);
        let path = ws.file_name(*file);
        let text = &violated[file];
        // `path:line:column` of the first declaration
        let first = also.map(|(file, range)| {
            let (line, column) =
                sysml_syntax::line_col(&violated[&file], usize::from(range.start()));
            format!("{}:{line}:{column}", ws.file_name(file))
        });
        match format {
            Format::Text => say(&Said {
                severity: Severity::Error,
                title: violation.says.to_string(),
                // the specification's own name for the constraint,
                // in the slot rustc puts an error code: it is what
                // somebody looking the rule up will search for
                id: Some(violation.rule),
                path,
                text,
                span: span(*range),
                label: Some(
                    violation
                        .detail
                        .clone()
                        .unwrap_or_else(|| format!("`{named}`")),
                ),
                helps: first
                    .iter()
                    .map(|first| format!("first declared at {first}"))
                    .collect(),
            }),
            Format::Json => {
                let mut said = serde_json::json!({
                    "path": path,
                    "rule": violation.rule,
                    "says": violation.says,
                    "element": named,
                });
                if let Some(detail) = &violation.detail {
                    said["detail"] = serde_json::json!(detail);
                }
                if let Some(first) = &first {
                    said["first"] = serde_json::json!(first);
                }
                violations.push(sysml_cli::at(text, *range, said))
            }
        }
    }

    // A root package of one's own named after one of the standard
    // library's resolves -- each side reads its own -- so it is said
    // alongside the names rather than counted among them.
    let mut collisions = Vec::new();
    let clashing = held_texts(&ws, &found.collisions);
    for c in &found.collisions {
        let file = ws.file_name(c.file);
        let text = &clashing[&c.file];
        match format {
            Format::Text => say(&Said {
                severity: Severity::Warning,
                title: c.what.clone(),
                id: None,
                path: file,
                text,
                span: span(c.range),
                label: None,
                helps: Vec::new(),
            }),
            Format::Json => collisions.push(sysml_cli::at(
                text,
                c.range,
                serde_json::json!({ "path": file, "message": c.what.clone() }),
            )),
        }
    }
    let sound = stats.unresolved == 0 && checked.violations.is_empty();
    if format == Format::Json {
        report(serde_json::json!({
            "command": "check",
            "ok": sound,
            "library": library.json(),
            "unreadable": [],
            "elements": ws.model().len(),
            "parse_errors": [],
            "resolved": stats.resolved,
            "references": total,
            "unresolved": unresolved,
            "library_unresolved": underneath.unresolved,
            "collisions": collisions,
            "violations": violations,
            "rules": {
                "held": checked.held.len(),
                "partly": checked.partly.len(),
                "unevaluated": checked.unevaluated.len(),
                "unevaluated_rules": checked
                    .unevaluated
                    .iter()
                    .map(|(rule, why)| serde_json::json!({ "rule": rule, "why": why }))
                    .collect::<Vec<_>>(),
                "partly_rules": checked
                    .partly
                    .iter()
                    .map(|(rule, elements, why)| {
                        serde_json::json!({ "rule": rule, "elements": elements, "why": why })
                    })
                    .collect::<Vec<_>>(),
            },
        }));
        return if sound {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if names.len() > limit {
        eprintln!("... and {} more", names.len() - limit);
    }
    let resolution = format!(
        "{} element(s), {}/{total} reference(s) resolved ({rate:.1}%)",
        ws.model().len(),
        stats.resolved
    );
    // A constraint some elements could not answer was not checked of
    // them, and saying "checked" of it would claim a check that was not
    // made: it is counted apart.
    let counted: Vec<String> = [
        (checked.partly.len(), "more only in part"),
        (checked.unevaluated.len(), "not evaluated"),
    ]
    .into_iter()
    .filter(|&(n, _)| n > 0)
    .map(|(n, how)| format!("{n} {how}"))
    .collect();
    let partly = match counted.is_empty() {
        true => String::new(),
        false => format!(" ({})", counted.join(", ")),
    };
    match askable {
        true => outln!(
            "{resolution}, {} constraint(s) checked{partly}, {} violation(s)",
            checked.held.len(),
            checked.violations.len()
        ),
        false => outln!("{resolution}"),
    }
    if sound {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The text of each file these findings are in, so they can be placed
/// after `ws` has been borrowed again to resolve. From the workspace
/// rather than a second read: `file_name` is a lossy rendering of the
/// path, so a path that is not UTF-8 would find nothing and place every
/// finding at 1:1.
fn held_texts(
    ws: &sysml_semantics::Workspace,
    findings: &[sysml_semantics::Finding],
) -> std::collections::HashMap<usize, String> {
    texts_of(ws, findings.iter().map(|f| f.file))
}

/// The same, of files named directly rather than through findings.
fn texts_of(
    ws: &sysml_semantics::Workspace,
    files: impl Iterator<Item = usize>,
) -> std::collections::HashMap<usize, String> {
    files
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|file| (file, ws.file_parse(file).syntax().text().to_string()))
        .collect()
}

/// How much of a directory parses, file by file.
///
/// A file that fails to parse, or cannot be read, fails the run: were it
/// to exit 0 whatever it found, the only way a script could tell would be
/// to read the rate out of the text -- and `--format json` prints that
/// text too.
fn corpus(dir: &Path, worst: usize, list_failures: bool, format: Format) -> ExitCode {
    let files = match sysml_semantics::find_model_files(dir) {
        Ok(files) => files,
        Err(err) => return Unreadable::refuse(dir, err, "corpus", format),
    };
    if files.is_empty() {
        // a directory that is not there and one with nothing under it
        // look the same from here
        if let Err(err) = std::fs::read_dir(dir) {
            return Unreadable::refuse(dir, err, "corpus", format);
        }
        eprintln!("no .sysml/.kerml files found under {}", dir.display());
        if format == Format::Json {
            report(serde_json::json!({
                "command": "corpus",
                "ok": false,
                "unreadable": [],
                "extensions": {},
                "failing": [],
            }));
        }
        return ExitCode::FAILURE;
    }

    struct Stat {
        total: usize,
        ok: usize,
        errors: usize,
    }
    let mut by_ext: std::collections::BTreeMap<String, Stat> = Default::default();
    let mut failing: Vec<(usize, PathBuf)> = Vec::new();
    let mut unreadable = Vec::new();

    for path in &files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                let failed = Unreadable {
                    path: path.display().to_string(),
                    verb: "read",
                    error: err.to_string(),
                };
                failed.say();
                unreadable.push(failed.json());
                continue;
            }
        };
        let parse = parse_file(path, &text);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("?")
            .to_string();
        let stat = by_ext.entry(ext).or_insert(Stat {
            total: 0,
            ok: 0,
            errors: 0,
        });
        stat.total += 1;
        stat.errors += parse.errors().len();
        if parse.ok() {
            stat.ok += 1;
        } else {
            failing.push((parse.errors().len(), path.clone()));
        }
    }
    failing.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let ok = failing.is_empty() && unreadable.is_empty();

    if format == Format::Json {
        // every failing file, not the worst few: a program works from the
        // list, as `check` gives it every unresolved name
        let extensions: serde_json::Map<String, serde_json::Value> = by_ext
            .iter()
            .map(|(ext, stat)| {
                let counted = serde_json::json!({
                    "files": stat.total,
                    "ok": stat.ok,
                    "errors": stat.errors,
                });
                (ext.clone(), counted)
            })
            .collect();
        let failing: Vec<serde_json::Value> = failing
            .iter()
            .map(|(errors, path)| {
                serde_json::json!({ "path": path.display().to_string(), "errors": errors })
            })
            .collect();
        report(serde_json::json!({
            "command": "corpus",
            "ok": ok,
            "unreadable": unreadable,
            "extensions": extensions,
            "failing": failing,
        }));
    } else {
        for (ext, stat) in &by_ext {
            outln!(
                ".{ext}: {}/{} files ok ({:.1}%), {} total error(s)",
                stat.ok,
                stat.total,
                100.0 * stat.ok as f64 / stat.total as f64,
                stat.errors
            );
        }
        if list_failures {
            for (errors, path) in &failing {
                outln!("FAIL {errors:5} {}", path.display());
            }
        } else if worst > 0 && !failing.is_empty() {
            outln!("\nworst {} file(s):", worst.min(failing.len()));
            for (errors, path) in failing.iter().take(worst) {
                outln!("  {errors:5} error(s)  {}", path.display());
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn parse_files(files: &[PathBuf], dump_tree: bool, format: Format) -> ExitCode {
    let mut total_errors = 0usize;
    let mut reported = Vec::new();
    let mut unreadable = Vec::new();
    for path in files {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                total_errors += 1;
                let failed = Unreadable {
                    path: path.display().to_string(),
                    verb: "read",
                    error: err.to_string(),
                };
                failed.say();
                unreadable.push(failed.json());
                continue;
            }
        };
        let parse = parse_file(path, &text);
        if dump_tree {
            // stdout is one JSON document when a program is reading, and
            // a tree in front of it would spoil that; a person reading
            // the tree can have it either way round
            match format {
                // `sysml parse --tree big.sysml | head` closes the pipe
                // after a screenful, and `println!` would panic on the rest:
                // a reader that has stopped reading is not an error, so
                // the output stops with it
                Format::Text => {
                    if !written(&format!("{:#?}\n", parse.syntax())) {
                        return ExitCode::SUCCESS;
                    }
                }
                Format::Json => eprintln!("{:#?}", parse.syntax()),
            }
        }
        total_errors += parse.errors().len();
        match format {
            Format::Text => {
                for diagnostic in parse.errors() {
                    print_diagnostic(path, &text, diagnostic);
                }
                let status = if parse.ok() { "ok" } else { "FAILED" };
                eprintln!(
                    "{}: {status} ({} error(s))",
                    path.display(),
                    parse.errors().len()
                );
            }
            Format::Json => reported.push(serde_json::json!({
                "path": path.display().to_string(),
                "ok": parse.ok(),
                "errors": parse
                    .errors()
                    .iter()
                    .map(|d| sysml_cli::at(&text, d.range, serde_json::json!({
                        "message": d.message.clone(),
                    })))
                    .collect::<Vec<_>>(),
            })),
        }
    }
    if format == Format::Json {
        report(serde_json::json!({
            "command": "parse",
            "ok": total_errors == 0,
            "unreadable": unreadable,
            "errors": total_errors,
            "files": reported,
        }));
    }
    if total_errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Write `text` to stdout, saying whether the reader is still there.
///
/// A reader that stops early -- `| head` -- closes the pipe, and what
/// `print!` does then is panic. Stopping is what the reader asked for,
/// and is no error of this command's. Any other failure is one, and ends
/// the run as it does in [`to_stdout`].
fn written(text: &str) -> bool {
    use std::io::Write as _;
    let mut out = std::io::stdout().lock();
    let failed = out
        .write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .err();
    drop(out);
    match failed {
        None => true,
        Some(err) if err.kind() == std::io::ErrorKind::BrokenPipe => false,
        Some(err) => stdout_failed(&err),
    }
}

/// One JSON document per run, on stdout.
fn report(value: serde_json::Value) {
    outln!(
        "{}",
        serde_json::to_string_pretty(&value).expect("a built value serializes")
    );
}

fn print_diagnostic(path: &Path, text: &str, diagnostic: &Diagnostic) {
    say(&Said {
        severity: Severity::Error,
        title: diagnostic.message.clone(),
        id: None,
        path: &path.display().to_string(),
        text,
        span: span(diagnostic.range),
        label: None,
        helps: Vec::new(),
    });
}

/// A finding, to whoever is watching the terminal.
///
/// Findings go to stderr so that `--format json` on stdout stays one
/// document, and so that a person can watch them go by while a program
/// reads the answer.
fn say(said: &Said<'_>) {
    eprintln!("{}", report::draw(said, *COLOUR.get().unwrap_or(&false)));
}

/// The bytes a finding is about.
fn span(range: sysml_syntax::TextRange) -> std::ops::Range<usize> {
    usize::from(range.start())..usize::from(range.end())
}

/// What is known about a name that resolved to nothing.
///
/// Two different mistakes, and only one is this name's. A name the
/// workspace declares somewhere wants an import -- so that is all that is
/// said, even though names are near it too: `MassValue` is answered by
/// `ISQBase::MassValue`, and every other name with `value` in it
/// underneath makes the answer worse. A name nothing declares is a wrong
/// one, and then the near ones are the whole answer.
///
/// A person acts on two or three and reads past the rest, so the sentence
/// stops there; the JSON carries what was found.
fn helps(meant: &sysml_semantics::Suggestion) -> Vec<String> {
    const ENOUGH: usize = 3;
    if !meant.elsewhere.is_empty() {
        return vec![format!(
            "it is declared as {}, which nothing here brings into scope -- an import would",
            listed(&meant.elsewhere, ENOUGH)
        )];
    }
    match meant.near.is_empty() {
        true => Vec::new(),
        false => vec![format!("did you mean {}?", listed(&meant.near, ENOUGH))],
    }
}

/// Names, quoted, as a sentence says them, and no more of them than a
/// reader will read.
fn listed(names: &[String], most: usize) -> String {
    let extra = names.len().saturating_sub(most);
    let quoted: Vec<String> = names
        .iter()
        .take(most)
        .map(|name| format!("`{name}`"))
        .chain((extra > 0).then(|| format!("{extra} other(s)")))
        .collect();
    let mut sentence = quoted.join(", ");
    // the last comma is an `or`, which is how a sentence says a list
    if let Some(last) = sentence.rfind(", ") {
        sentence.replace_range(last..last + 2, " or ");
    }
    sentence
}

/// Talk to a model server. Every answer is the server's own JSON, so
/// what comes back is what the standard says came back; the text form
/// lists the one line a person reads it for.
fn api_command(
    server: &str,
    timeout: std::time::Duration,
    what: &ApiCommand,
    format: Format,
    bare: bool,
) -> ExitCode {
    let client = api::Client::new(server, timeout);
    let answered = match what {
        ApiCommand::Projects => client
            .projects()
            .map(|ps| (ps.iter().map(project_line).collect(), json_of(&ps))),
        ApiCommand::Project { project } => client
            .project(project)
            .map(|p| (vec![project_line(&p)], json_of(&p))),
        ApiCommand::NewProject { name } => client
            .create_project(name)
            .map(|p| (vec![project_line(&p)], json_of(&p))),
        ApiCommand::Commits { project } => client
            .commits(project)
            .map(|cs| (cs.iter().map(commit_line).collect(), json_of(&cs))),
        ApiCommand::Elements { project, commit } => client.elements(project, commit).map(|es| {
            let lines = es.iter().map(element_line).collect();
            (lines, serde_json::Value::Array(es))
        }),
        ApiCommand::Element {
            project,
            commit,
            element,
        } => client
            .element(project, commit, element)
            .map(|e| (vec![element_line(&e)], e)),
        ApiCommand::Push {
            paths,
            project,
            message,
            library,
            include_library,
        } => {
            let sent = exported(paths, library, bare, *include_library, format);
            let (json, elements, borrowed) = match sent {
                Ok(sent) => sent,
                Err(refused) => return refused,
            };
            let changes: Vec<serde_json::Value> = json.as_array().cloned().unwrap_or_default();
            client.create_commit(project, message, &changes).map(|c| {
                (
                    // the count of what was sent on its own line, so
                    // the sentence a script reads is the one it always
                    // read and the warning is beside it rather than
                    // inside it
                    [format!("{} element(s) as commit {}", elements, c.id)]
                        .into_iter()
                        .chain(library_share(borrowed))
                        .collect(),
                    serde_json::to_value(&c).expect("serializable"),
                )
            })
        }
    };
    match answered {
        Ok((lines, json)) => {
            match format {
                Format::Text => {
                    for line in lines {
                        outln!("{line}");
                    }
                }
                Format::Json => report(json),
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {}: {err}", api::redacted(server));
            ExitCode::FAILURE
        }
    }
}

fn json_of<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).expect("serializable")
}

fn project_line(project: &api::Project) -> String {
    format!("{} {}", project.id, project.name.as_deref().unwrap_or(""))
}

fn commit_line(commit: &api::Commit) -> String {
    format!(
        "{} {}",
        commit.id,
        commit.description.as_deref().unwrap_or("")
    )
}

fn element_line(element: &serde_json::Value) -> String {
    let at = |key: &str| element[key].as_str().unwrap_or("").to_string();
    format!("{} {} {}", at("@id"), at("@type"), at("declaredName"))
}
