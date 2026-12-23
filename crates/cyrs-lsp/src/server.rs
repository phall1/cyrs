//! The server's state, and what changes it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use cyrs_db::{Database, FileId};
use cyrs_lang_services::{diagnostics, dialect_of};
use cyrs_project::ProjectManifest;
use cyrs_schema::SchemaProvider;
use cyrs_syntax::LineIndex;
use lsp_server::{ErrorCode, Message, Notification, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidChangeWorkspaceFolders, DidCloseTextDocument,
    DidOpenTextDocument, DidSaveTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::{FileChangeType, FileEvent, InitializeParams, PublishDiagnosticsParams, Uri};
use serde::de::DeserializeOwned;

use crate::convert::path_of;
use crate::options::Options;
use crate::requests;

/// A language server without a transport: [`Server::handle`] takes one message
/// and returns those to send back.
pub struct Server {
    pub(crate) db: Database,
    pub(crate) files: BTreeMap<PathBuf, File>,
    pub(crate) options: Options,
    pub(crate) project: Option<ProjectManifest>,
    /// From the options; the project's applies if there is none.
    schema: Option<Arc<dyn SchemaProvider>>,
    /// Directories in which no project was found, so as not to look again.
    without_project: BTreeSet<PathBuf>,
    /// File system events not yet acted on, and when the first arrived.
    events: Vec<FileEvent>,
    events_since: Option<Instant>,
    shut_down: bool,
    outbox: Vec<Message>,
}

/// A file the server knows.
#[derive(Debug)]
pub(crate) struct File {
    pub(crate) id: FileId,
    /// As the client spells it.
    pub(crate) uri: Uri,
    /// The client has it open, so its text comes from the client and what is
    /// on disk does not matter.
    in_editor: bool,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("files", &self.files)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// A server for the client that sent these `initialize` parameters.
    #[must_use]
    pub fn new(params: InitializeParams) -> Self {
        let options = Options::parse(params.initialization_options);
        let schema = options.schema();
        let mut db = Database::new();
        db.set_schema(schema.clone());
        let mut server = Self {
            db,
            files: BTreeMap::new(),
            options,
            project: None,
            schema,
            without_project: BTreeSet::new(),
            events: Vec::new(),
            events_since: None,
            shut_down: false,
            outbox: Vec::new(),
        };
        for folder in params.workspace_folders.into_iter().flatten() {
            server.find_project(&path_of(&folder.uri));
        }
        server
    }

    /// Whether the client has asked the server to shut down. What it sends
    /// after that, other than `exit`, is refused.
    #[must_use]
    pub fn is_shut_down(&self) -> bool {
        self.shut_down
    }

    /// Handles one message from the client.
    pub fn handle(&mut self, message: Message) -> Vec<Message> {
        if self.wait() == Some(Duration::ZERO) {
            self.apply_events();
        }
        match message {
            Message::Request(request) if self.shut_down => {
                let code = ErrorCode::InvalidRequest as i32;
                let refusal = "the server is shutting down".to_owned();
                self.outbox
                    .push(Response::new_err(request.id, code, refusal).into());
            }
            Message::Request(request) if request.method == "shutdown" => {
                self.shut_down = true;
                self.outbox.push(Response::new_ok(request.id, ()).into());
            }
            Message::Request(request) => {
                let response = requests::answer(self, request);
                self.outbox.push(response.into());
            }
            Message::Notification(notification) => {
                let method = notification.method.clone();
                if let Err(error) = self.notified(notification) {
                    tracing::warn!("ignoring {method}: {error}");
                }
            }
            Message::Response(_) => {}
        }
        std::mem::take(&mut self.outbox)
    }

    /// How long to wait for the next message before calling
    /// [`Server::timed_out`]; `None` means for ever.
    #[must_use]
    pub fn wait(&self) -> Option<Duration> {
        let since = self.events_since?;
        Some(self.options.debounce().saturating_sub(since.elapsed()))
    }

    /// Does what was put off, now that [`Server::wait`] has passed.
    pub fn timed_out(&mut self) -> Vec<Message> {
        self.apply_events();
        std::mem::take(&mut self.outbox)
    }

    fn notified(&mut self, notification: Notification) -> Result<()> {
        fn params<N>(notification: Notification) -> serde_json::Result<N::Params>
        where
            N: lsp_types::notification::Notification,
            N::Params: DeserializeOwned,
        {
            serde_json::from_value(notification.params)
        }
        match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let document = params::<DidOpenTextDocument>(notification)?.text_document;
                self.opened(document.uri, document.text);
            }
            DidChangeTextDocument::METHOD => {
                let change = params::<DidChangeTextDocument>(notification)?;
                // Each change is a whole text; the last one stands.
                if let Some(last) = change.content_changes.into_iter().next_back() {
                    self.changed(&change.text_document.uri, last.text);
                }
            }
            DidSaveTextDocument::METHOD => {
                let saved = params::<DidSaveTextDocument>(notification)?;
                if let Some(text) = saved.text {
                    self.changed(&saved.text_document.uri, text);
                }
            }
            DidCloseTextDocument::METHOD => {
                let closed = params::<DidCloseTextDocument>(notification)?;
                self.closed(&closed.text_document.uri);
            }
            // A browser has no file system to watch, nor a clock that works.
            DidChangeWatchedFiles::METHOD if !cfg!(target_family = "wasm") => {
                self.events
                    .extend(params::<DidChangeWatchedFiles>(notification)?.changes);
                self.events_since.get_or_insert_with(Instant::now);
            }
            DidChangeWorkspaceFolders::METHOD => {
                let event = params::<DidChangeWorkspaceFolders>(notification)?.event;
                for folder in event.removed {
                    self.forget_folder(&path_of(&folder.uri));
                }
                for folder in event.added {
                    self.find_project(&path_of(&folder.uri));
                }
            }
            other => tracing::debug!("not interested in {other}"),
        }
        Ok(())
    }

    fn opened(&mut self, uri: Uri, text: String) {
        let path = path_of(&uri);
        self.find_project(path.parent().unwrap_or(Path::new("")));
        let id = self.load(&path, text, Some(uri));
        self.publish(id);
    }

    fn changed(&mut self, uri: &Uri, text: String) {
        if let Some(file) = self.files.get(&path_of(uri)) {
            let id = file.id;
            let _ = self.db.update_file(id, text);
            self.publish(id);
        }
    }

    /// A member of the project stays, with the text it has on disk.
    fn closed(&mut self, uri: &Uri) {
        let path = path_of(uri);
        let is_member = |project: &ProjectManifest| project.members.contains(&path);
        let on_disk = self.project.as_ref().filter(|p| is_member(p));
        let on_disk = on_disk.and_then(|_| std::fs::read_to_string(&path).ok());
        if let Some(file) = self.files.get_mut(&path) {
            file.in_editor = false;
            match on_disk {
                Some(text) => {
                    let _ = self.db.update_file(file.id, text);
                }
                None => self.forget(&path),
            }
            self.send_diagnostics(uri.clone(), Vec::new());
        }
    }

    /// Adds a file or replaces its text. `uri` is for one from the editor.
    fn load(&mut self, path: &Path, text: String, uri: Option<Uri>) -> FileId {
        let in_editor = uri.is_some();
        if let Some(file) = self.files.get_mut(path) {
            let _ = self.db.update_file(file.id, text);
            file.in_editor |= in_editor;
            file.uri = uri.unwrap_or_else(|| file.uri.clone());
            return file.id;
        }
        let dialect = dialect_of(self.project.as_ref(), path, self.options.dialect());
        let id = self.db.open_file(path, text, dialect);
        let own = || cyrs_lang_services::file_uri(path).parse().ok();
        if let Some(uri) = uri.or_else(own) {
            let file = File { id, uri, in_editor };
            self.files.insert(path.to_path_buf(), file);
        }
        id
    }

    fn forget(&mut self, path: &Path) {
        if let Some(file) = self.files.remove(path) {
            let _ = self.db.remove_file(file.id);
        }
    }

    /// Loads the project that `dir` is in, unless one is loaded: its schema
    /// and its members.
    fn find_project(&mut self, dir: &Path) {
        if self.project.is_some() || !self.without_project.insert(dir.to_path_buf()) {
            return;
        }
        let Some(manifest) = cyrs_project::discover(dir) else {
            return;
        };
        match cyrs_project::load_from_toml_path(&manifest) {
            Ok(project) => self.set_project(project),
            Err(error) => tracing::warn!("ignoring {}: {error}", manifest.display()),
        }
    }

    fn set_project(&mut self, project: ProjectManifest) {
        let schema = project.schema.clone();
        let schema = schema.map(|schema| Arc::new(schema) as Arc<dyn SchemaProvider>);
        self.db.set_schema(self.schema.clone().or(schema));
        let members = project.members.clone();
        self.project = Some(project);
        for path in members {
            if self.files.get(&path).is_none_or(|file| !file.in_editor)
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                self.load(&path, text, None);
            }
        }
        // They were checked without the schema.
        let open = self.files.values().filter(|file| file.in_editor);
        for id in open.map(|file| file.id).collect::<Vec<_>>() {
            self.publish(id);
        }
    }

    fn drop_project(&mut self) {
        self.project = None;
        self.without_project.clear();
        self.db.set_schema(self.schema.clone());
    }

    fn forget_folder(&mut self, folder: &Path) {
        let inside = |(path, file): (&PathBuf, &File)| {
            (path.starts_with(folder) && !file.in_editor).then(|| path.clone())
        };
        for path in self.files.iter().filter_map(inside).collect::<Vec<_>>() {
            self.forget(&path);
        }
        let project = self.project.as_ref();
        if project.is_some_and(|project| project.manifest_dir.starts_with(folder)) {
            self.drop_project();
        }
    }

    /// Acts on the collected file system events, once per file.
    fn apply_events(&mut self) {
        self.events_since = None;
        let events = std::mem::take(&mut self.events).into_iter();
        let latest: BTreeMap<PathBuf, (Uri, FileChangeType)> = events
            .map(|event| (path_of(&event.uri), (event.uri, event.typ)))
            .collect();
        for (path, (uri, change)) in latest {
            if self.is_configuration(&path) {
                let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
                self.drop_project();
                self.find_project(&folder);
            } else if self.files.get(&path).is_some_and(|file| file.in_editor) {
                // The editor will say if its text changes too.
            } else if change == FileChangeType::DELETED {
                self.forget(&path);
                self.send_diagnostics(uri, Vec::new());
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                let id = self.load(&path, text, None);
                self.publish(id);
            }
        }
    }

    /// Whether `path` is a project's manifest or the schema it names.
    fn is_configuration(&self, path: &Path) -> bool {
        let schema = self.project.as_ref().and_then(|project| {
            let schema = project.schema_path.as_ref()?;
            Some(project.manifest_dir.join(schema))
        });
        path.file_name()
            .is_some_and(|name| name == "cypher-project.toml")
            || schema.is_some_and(|schema| schema == path)
    }

    fn publish(&mut self, id: FileId) {
        let Some(file) = self.files.values().find(|file| file.id == id) else {
            return;
        };
        let (Ok(source), Ok(found)) = (
            self.db.source_of(id),
            diagnostics(&self.db, id, self.project.as_ref(), self.options.lints),
        ) else {
            return;
        };
        let index = LineIndex::new(&source);
        let uri = file.uri.clone();
        let found = found
            .iter()
            .map(|d| cyrs_diag::to_lsp(d, &uri, &index))
            .collect();
        self.send_diagnostics(uri, found);
    }

    fn send_diagnostics(&mut self, uri: Uri, diagnostics: Vec<lsp_types::Diagnostic>) {
        let params = PublishDiagnosticsParams::new(uri, diagnostics, None);
        let method = PublishDiagnostics::METHOD.to_owned();
        self.outbox.push(Notification::new(method, params).into());
    }
}
