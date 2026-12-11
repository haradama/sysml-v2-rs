//! The three layers a question is answered against.
//!
//! The standard library is parsed and resolved once at startup and never
//! again. The project is that workspace cloned, with every model file in
//! the client's folders added and resolved. The analysis is the project
//! cloned again, with every open document on top -- because a buffer that
//! has stopped matching what is on disk is what the editor is looking at,
//! and the file underneath must be left out rather than declared twice.
//!
//! Each layer is thrown away and rebuilt when the one below it moves: a
//! keystroke rebuilds the top one, and the library is not parsed again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lsp_types::Url;
use sysml_semantics::Workspace;

use crate::{Analysis, Files, Server};

/// Where the standard library the server answers against comes from.
pub(crate) enum Library {
    /// A directory the client named, through `libraryPath` or
    /// `SYSML_LIBRARY_PATH`.
    At(PathBuf),
    /// The copy built into this binary, which is what a client that says
    /// nothing gets. An editor extension that was installed and nothing
    /// else is the common case, and a language server that reports every
    /// name in every file as unresolved until somebody finds a path is
    /// not much of one.
    BuiltIn,
    /// None at all, which `noLibrary` asks for.
    ///
    /// Loading and resolving the library is the whole of what starting
    /// costs, and a client that is not asking about a model -- a test of
    /// how the server handles a malformed notification, an editor
    /// opening a scratch buffer -- pays it for nothing.
    None,
}

/// The directory the library built in is written out to, with every file
/// in it saying what the binary holds, or `None` where it cannot be.
///
/// Under the OS cache directory, named by the release and by a hash of
/// what the files say, so that two builds holding different copies never
/// share one, and a copy found there already is taken as it is only when
/// it says the same. Each file is written beside its place and renamed
/// into it, so a server starting while another writes the same copy reads
/// either the old file whole or the new one whole.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn written_out_library() -> Option<PathBuf> {
    // FNV-1a over every name and text: cheap enough to do on every open,
    // and what tells this binary's copy from another's
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, text) in sysml_stdlib::FILES {
        for byte in name.bytes().chain([0]).chain(text.bytes()).chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let dir = cache_home()?
        .join("sysml-lsp")
        .join(format!("library-{}-{hash:016x}", sysml_stdlib::RELEASE));
    for (name, text) in sysml_stdlib::FILES {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|held| held == text.as_bytes()) {
            continue;
        }
        std::fs::create_dir_all(path.parent()?).ok()?;
        // a name no other writer uses, the servers of one process too
        static WRITTEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let partial = path.with_extension(format!(
            "partial-{}-{}",
            std::process::id(),
            WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&partial, text).ok()?;
        if std::fs::rename(&partial, &path).is_err() {
            let _ = std::fs::remove_file(&partial);
            held_by_another(&path, text).then_some(())?;
        }
    }
    std::fs::canonicalize(&dir).ok()
}

/// Whether a file the rename could not replace is already what was to be
/// written there. Windows refuses to replace a file another server holds
/// open, and that server wrote the same library.
#[cfg(windows)]
fn held_by_another(path: &std::path::Path, text: &str) -> bool {
    std::fs::read(path).is_ok_and(|held| held == text.as_bytes())
}

/// Elsewhere a rename replaces what is there, open or not, so one that
/// failed left nothing written.
#[cfg(not(any(windows, target_family = "wasm")))]
fn held_by_another(_: &std::path::Path, _: &str) -> bool {
    false
}

#[cfg(target_family = "wasm")]
pub(crate) fn written_out_library() -> Option<PathBuf> {
    None
}

/// Where this OS keeps what a program may rebuild: `$XDG_CACHE_HOME` or
/// `~/.cache`, `~/Library/Caches`, `%LOCALAPPDATA%`, and the temporary
/// directory where none of those is set.
#[cfg(not(target_family = "wasm"))]
fn cache_home() -> Option<PathBuf> {
    let set = |var: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    #[cfg(windows)]
    let home = set("LOCALAPPDATA");
    #[cfg(target_os = "macos")]
    let home = set("HOME").map(|home| home.join("Library").join("Caches"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let home = set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|home| home.join(".cache")));
    Some(home.unwrap_or_else(std::env::temp_dir))
}

impl Server {
    pub(crate) fn new(
        files: Files,
        wanted: Library,
        roots: &[PathBuf],
        excluded: &[PathBuf],
    ) -> Server {
        let mut library = Workspace::new();
        let mut library_dir = match &wanted {
            Library::At(dir) => Some(dir.clone()),
            _ => None,
        };
        let mut complaints = Vec::new();
        // The copy built in is no file, and a definition inside it has no
        // URL to jump to: go-to-definition on `Part` would answer null. Where
        // there is a filesystem it is written out once per release to a
        // cache directory and read under those paths, which is then the
        // library's directory as a named one would be. Where there is
        // none (the browser's worker), or the cache cannot be written, it
        // keeps the names it was built with and a jump into it still
        // answers nothing.
        let mut built_in_dir = None;
        let mut built_in = |library: &mut Workspace| {
            let home = match &files {
                Files::Disk => written_out_library(),
                Files::Handed(_) => None,
            };
            for (name, text) in sysml_stdlib::FILES {
                match &home {
                    Some(dir) => library.add_file(dir.join(name).to_string_lossy(), text),
                    None => library.add_file(*name, text),
                };
            }
            built_in_dir = home;
        };
        match &wanted {
            // A named directory that will not load falls back to the
            // copy built in, and says so where the launcher can read it.
            //
            // Degrading to an *empty* library, silently, would be worse:
            // one mistyped `sysml.library.path` and every name in every
            // file underlined as unresolved, with nothing anywhere saying
            // why. The command line and the MCP server do not do that,
            // and here a wrong path must not cost the editor every name
            // in the model rather than the library the client meant.
            Library::At(dir) => {
                // Read before any of it is declared: half a library is
                // worse than the copy built in, since the names it does
                // declare resolve and the ones it does not are reported
                // as though the model were wrong. The complaint names
                // the file rather than the directory -- one unreadable
                // file among many is otherwise a refusal with
                // nothing to act on.
                //
                // The walk takes what it can reach, so a path that is
                // not there is a directory with nothing under it.
                let mut read = Vec::new();
                let mut unreadable = None;
                for path in files.under(dir) {
                    match files.read(&path) {
                        Some(text) => read.push((path, text)),
                        None => {
                            unreadable = Some(path);
                            break;
                        }
                    }
                }
                match unreadable {
                    Some(path) => {
                        complaints.push(format!(
                            "cannot read {} from the library at {}; \
                             using the copy built in",
                            path.display(),
                            dir.display()
                        ));
                        built_in(&mut library);
                    }
                    None if read.is_empty() => {
                        complaints.push(format!(
                            "no .sysml/.kerml files under the library at {}; \
                             using the copy built in",
                            dir.display()
                        ));
                        built_in(&mut library);
                    }
                    None => {
                        for (path, text) in read {
                            library.add_file(path.to_string_lossy(), &text);
                        }
                    }
                }
            }
            Library::BuiltIn => built_in(&mut library),
            Library::None => {}
        }
        // resolve the library once; the caches are cloned into every
        // layer above, so this cost is paid only at startup
        library.resolve_all();
        // a named directory that falls back to the copy built in is left
        // out of the project still, and the copy is the library
        let mut excluded_dirs: Vec<PathBuf> = library_dir.iter().cloned().collect();
        if let Some(dir) = built_in_dir {
            excluded_dirs.push(dir.clone());
            library_dir = Some(dir);
        }
        // by the path with every link resolved, since what it is
        // compared against is an open document's resolved path
        let resolved_library_dir = library_dir.as_deref().map(|dir| files.resolved(dir));
        Server {
            files,
            complaints,
            library,
            roots: roots.to_vec(),
            library_dir: resolved_library_dir,
            // the library is already loaded, so its own files are never
            // part of the project even when a workspace folder holds them
            excluded: excluded_dirs
                .into_iter()
                .chain(excluded.iter().cloned())
                .collect(),
            project_files: Vec::new(),
            project: None,
            project_index: HashMap::new(),
            substituted: HashSet::new(),
            docs: HashMap::new(),
            languages: HashMap::new(),
            analysis: None,
            published: HashMap::new(),
            layout: sysml_syntax::fmt::Layout::default(),
            skin: sysml_diagram::Skin::default(),
            watch_files: false,
        }
    }
    /// Every model file under the workspace folders.
    ///
    /// Scanned again each time the project layer is built rather than
    /// once at startup: a file written, renamed or removed while the
    /// editor is open belongs to the project too, and one that was only
    /// ever scanned at startup dropped out of the analysis the moment
    /// the buffer holding it was closed.
    fn scan(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self
            .roots
            .iter()
            .flat_map(|root| self.files.under(root))
            .filter(|path| !self.excluded.iter().any(|dir| path.starts_with(dir)))
            .collect();
        files.sort();
        files.extend(self.beside_open_documents());
        // one file under two spellings -- a link, or a directory reached
        // by another name -- would be declared twice, and every name in
        // it would then collide with itself. The scan's own spelling
        // wins, so a file the project already holds keeps its place.
        let mut seen = HashSet::new();
        files.retain(|path| seen.insert(self.files.resolved(path)));
        files
    }
    /// The model files beside an open document.
    ///
    /// A document is read in the company it was written in, even where the
    /// workspace folders do not reach it. A vendored corpus is excluded so
    /// that opening one file does not pay for reading all of it -- but half a
    /// model read on its own reports every name its other half declares as
    /// unresolved, which is a complaint about the exclusion rather than about
    /// the model.
    ///
    /// The document's own directory and the tree below it. The standard
    /// library is the one directory this does not read: it is loaded once at
    /// startup, and a second copy collides with the first at every name.
    fn beside_open_documents(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for url in self.docs.keys() {
            // A document that is no file -- an editor's untitled buffer
            // -- is beside nothing, and one of the library's own is
            // beside the library, which is loaded already.
            let Some(dir) = self
                .file_of(url)
                .filter(|path| !self.is_library_file(path))
                .and_then(|path| path.parent().map(Path::to_path_buf))
            else {
                continue;
            };
            // How far below the document to read. A directory the
            // workspace pointed at is read to the bottom, which is the
            // reach the preview offers to draw: a folder that is open,
            // or one the project was told to leave out and a document
            // has been opened inside anyway. A document from anywhere
            // else gets the files beside it and no more -- its directory
            // could be a home directory, or the root of the filesystem,
            // and walking either of those is not reading a model.
            let pointed_at = (self.roots.iter())
                .chain(self.excluded.iter())
                .any(|top| dir.starts_with(top));
            // The exclusions hold, except around a document actually
            // opened inside one: that directory is what is being read,
            // whatever the project as a whole was told to leave out. A
            // document none of them covers keeps them, so a file at the
            // top of a repository does not drag a vendored corpus in
            // behind it.
            let reaching_in = self.excluded.iter().any(|left| dir.starts_with(left));
            let beside = if pointed_at {
                self.files.under(&dir)
            } else {
                self.files.inside(&dir)
            };
            for path in beside {
                if reaching_in || !self.excluded.iter().any(|left| path.starts_with(left)) {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }
    /// Whether the files beside a document are read only because it is
    /// open: it is outside every workspace folder, or in a directory the
    /// project leaves out. The library is beside nothing, being loaded
    /// already.
    pub(crate) fn read_for_being_open(&self, path: &Path) -> bool {
        let reached = self.roots.iter().any(|root| path.starts_with(root));
        let left_out = self.excluded.iter().any(|dir| path.starts_with(dir));
        (!reached || left_out) && !self.is_library_file(path)
    }
    /// Whether a path is the standard library's own.
    fn is_library_file(&self, path: &Path) -> bool {
        self.library_dir
            .as_ref()
            .is_some_and(|dir| path.starts_with(dir))
    }
    /// Whether an open document is a file the project layer does not
    /// hold, which is the moment the files beside it have yet to be read.
    pub(crate) fn outside_the_project(&self, uri: &Url) -> bool {
        let Some(path) = self.file_of(uri) else {
            return false;
        };
        // A buffer that is no file -- an editor's untitled document --
        // sits beside nothing, so there is no directory to go and read
        // and no reason to build the layer below again. On a filesystem
        // such a buffer has no path at all and never reached here; where
        // the files are handed over, everything the client can name has
        // one, and this is what tells the two apart.
        if path.parent().is_none_or(|dir| dir.as_os_str().is_empty()) {
            return false;
        }
        !self.is_library_file(&path) && !self.project_index.contains_key(&path)
    }
    /// Library + every project file whose buffer, if it has one, still
    /// says what the file says.
    ///
    /// A file an editor has changed is left out here and added by
    /// [`Server::analysis`] from its buffer instead, so that what the
    /// editor shows is what resolves -- and so that nothing is declared
    /// twice. A file merely opened is not left out: its buffer and the
    /// disk agree, so the layer below can speak for it, and rebuilding
    /// this layer on every open and close would be the slowest thing this
    /// server did.
    fn project(&mut self) -> &Workspace {
        if self.project.is_none() {
            self.project_files = self.scan();
            // by the path with every link resolved, which is the one
            // spelling two clients' URLs for the same file agree on
            let open: HashMap<PathBuf, &String> = self
                .docs
                .iter()
                .filter_map(|(url, text)| Some((self.file_of(url)?, text)))
                .collect();
            let mut ws = self.library.clone();
            let mut added = Vec::new();
            let mut index = HashMap::new();
            let mut substituted = HashSet::new();
            for path in &self.project_files {
                // a listed file can still be unreadable: gone since the
                // scan, or never text in the first place
                let Some(text) = self.files.read(path) else {
                    continue;
                };
                let real = self.files.resolved(path);
                if open.get(&real).is_some_and(|buffer| **buffer != text) {
                    substituted.insert(real);
                    continue;
                }
                let file = ws.add_file(path.to_string_lossy(), &text);
                index.insert(real, file);
                added.push(file);
            }
            let unresolved = ws.clone();
            ws.resolve_files(&added);
            let waiting = waiting_on_a_name(&ws, &added);
            if !waiting.is_empty() {
                ws = unresolved;
                added.retain(|it| !waiting.contains(it));
                ws.resolve_files(&added);
            }
            self.project_index = index;
            self.substituted = substituted;
            self.project = Some(ws);
        }
        self.project.as_ref().expect("just built")
    }
    /// Cached analysis of library + project + open documents (recomputed
    /// lazily after a document change).
    pub(crate) fn analysis(&mut self) -> &mut Analysis {
        if self.analysis.is_none() {
            let mut ws = self.project().clone();
            let mut doc_files = HashMap::new();
            let mut open = Vec::new();
            for (url, text) in &self.docs {
                // A document the layer below already read, byte for
                // byte, is that file rather than a second copy of it:
                // declared twice, every name in it collides with itself.
                match self
                    .file_of(url)
                    .and_then(|path| self.project_index.get(&path))
                {
                    Some(file) => doc_files.insert(url.clone(), *file),
                    None => {
                        let file = ws.add_file(self.workspace_name(url), text);
                        open.push(file);
                        doc_files.insert(url.clone(), file)
                    }
                };
            }
            // and the files the layer below left for this one
            let left = self.project_index.values().copied();
            open.extend(left.filter(|&it| !ws.is_resolved(it)));
            open.sort_unstable();
            open.dedup();
            ws.resolve_files(&open);
            self.analysis = Some(Analysis {
                ws,
                doc_files,
                indexed: HashMap::new(),
            });
        }
        self.analysis.as_mut().expect("just built")
    }
    /// Whether the project layer's copy of `uri` has stopped saying what
    /// the buffer says, which is the moment that layer has to be built
    /// again without it.
    pub(crate) fn contradicted(&self, uri: &Url) -> bool {
        let Some(file) = self
            .file_of(uri)
            .and_then(|path| self.project_index.get(&path))
        else {
            return false;
        };
        // the layer holds that file only while it is built, and a
        // document this server is not holding contradicts nothing
        self.project
            .as_ref()
            .zip(self.docs.get(uri))
            .is_some_and(|(ws, text)| ws.file_parse(*file).syntax().text() != text.as_str())
    }
    /// The document a file stands for: its URL, and the text the analysis was
    /// built from.
    ///
    /// The text comes from the workspace's own parse rather than from the
    /// buffer or the disk. Every range this server hands out was measured
    /// against that text, and a project file can change on disk between one
    /// analysis and the next: read afresh, an old offset lands somewhere else
    /// -- inside a character, and the server died where it sliced.
    ///
    /// The path is answered as the workspace folder spelled it. Resolving it
    /// through its links would name the same file a second way, and the editor
    /// following the answer would open a file this server did not think it
    /// had.
    pub(crate) fn document(&mut self, file: usize) -> Option<(Url, String)> {
        let analysis = self.analysis();
        // An open document is answered in the spelling its own client
        // used. VSCode percent-encodes characters this crate's URL type
        // leaves alone, and an editor may have resolved a symlinked
        // folder the scan did not, so a URL built here from the path
        // would name a file the client does not think it has open.
        let spelled = analysis
            .doc_files
            .iter()
            .find(|(_, held)| **held == file)
            .map(|(url, _)| url.clone());
        let name = analysis.ws.file_name(file).to_string();
        let text = analysis.ws.file_parse(file).syntax().text().to_string();
        let url = match spelled {
            Some(url) => url,
            // anything else is named by its path
            None => self.files.url_of(std::path::Path::new(&name))?,
        };
        Some((url, text))
    }
    /// Whether an edit may be written to the file. The project's own
    /// files may be, open or not; the standard library may not.
    pub(crate) fn writable(&mut self, file: usize) -> bool {
        let analysis = self.analysis();
        if analysis.doc_files.values().any(|held| *held == file) {
            return true;
        }
        let name = analysis.ws.file_name(file).to_string();
        self.project_files
            .iter()
            .any(|path| path.to_string_lossy() == name)
    }
    /// The dialect a document is written in.
    ///
    /// A URI that ends in a suffix this server knows settles it. One
    /// that does not -- an `untitled:` buffer, a file read out of
    /// version control -- has only the `languageId` its client declared
    /// when it opened the document, and taking KerML for SysML there
    /// reads `class` and `feature` as ordinary names.
    pub(crate) fn dialect_of(&self, uri: &Url) -> sysml_syntax::Dialect {
        match std::path::Path::new(uri.path())
            .extension()
            .and_then(|ext| ext.to_str())
        {
            Some(ext) if ext.eq_ignore_ascii_case("kerml") => sysml_syntax::Dialect::KerML,
            Some(ext) if ext.eq_ignore_ascii_case("sysml") => sysml_syntax::Dialect::SysML,
            _ => self
                .languages
                .get(uri)
                .copied()
                .unwrap_or(sysml_syntax::Dialect::SysML),
        }
    }
    /// What to call an open buffer inside the workspace.
    ///
    /// `Workspace::add_file` reads the dialect off the name it is given,
    /// and a buffer with no file behind it carries nothing it can read.
    /// A name ending in the right suffix is all it needs.
    pub(crate) fn workspace_name(&self, uri: &Url) -> String {
        let name = uri.to_string();
        match self.dialect_of(uri) {
            sysml_syntax::Dialect::KerML
                if sysml_syntax::Dialect::from_path(&name) != sysml_syntax::Dialect::KerML =>
            {
                format!("{name}.kerml")
            }
            _ => name,
        }
    }
}

/// The files of `added` that cannot be resolved for good without the
/// buffers: those that name something the project does not hold, and
/// those that name something in one of them.
///
/// A name missing from the project may be declared in a buffer added to
/// it -- a file an editor has changed, a new one not yet saved -- and the
/// file naming it is then to be resolved against that. Resolved once
/// already, it would not come out the same: what a file resolves to is
/// written into the model, as relationships, values and implied
/// specializations, and what was written with a name missing would stand
/// beside what is written with it there. So these are left unresolved in
/// the layer that is kept, and resolved with the buffers.
fn waiting_on_a_name(ws: &Workspace, added: &[usize]) -> HashSet<usize> {
    let missing = ws.unresolved().iter().map(|it| it.file);
    let mut waiting: HashSet<usize> = missing.filter(|it| added.contains(it)).collect();
    if waiting.is_empty() {
        return waiting;
    }
    let names: HashSet<(usize, usize)> = ws
        .references()
        .iter()
        .filter_map(|it| Some((it.file, ws.element_place(it.target)?.0)))
        .filter(|(from, to)| from != to && added.contains(from))
        .collect();
    loop {
        let reached = names
            .iter()
            .filter(|(from, to)| waiting.contains(to) && !waiting.contains(from));
        let reached: Vec<usize> = reached.map(|&(from, _)| from).collect();
        if reached.is_empty() {
            return waiting;
        }
        waiting.extend(reached);
    }
}
