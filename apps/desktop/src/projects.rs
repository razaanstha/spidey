//! Desktop project registry. Each project opens an independent crawler and workspace database.
#[path = "project_favicons.rs"]
mod favicons;

use super::{HomeCleanup, ProjectWorkspace, Request, Workspace, field};
use crate::engine;
use favicons::ProjectFavicons;
use rune::{TextEdit, Tx, Waker};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    mem,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use url::{Host, Url};

const LEGACY_PROJECT: u64 = 0;

#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub website: String,
    #[serde(skip)]
    draft: bool,
    #[serde(default)]
    saved_activity: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crawl_settings: Option<CrawlSettings>,
}

#[derive(Clone, Serialize, Deserialize)]
struct CrawlSettings {
    robots: String,
    user_agent: String,
    #[serde(default)]
    javascript_rendering: bool,
}

fn robots_policy(value: &str) -> &'static str {
    match value {
        "ignore" => "ignore",
        "report" => "report",
        _ => "respect",
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Registry {
    version: u32,
    projects: Vec<Project>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    draft_projects: Vec<Project>,
    tabs: Vec<u64>,
    active: Option<u64>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    column_widths: HashMap<u64, HashMap<String, f32>>,
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    hidden_projects: HashSet<u64>,
    #[serde(default)]
    last_project_id: u64,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    deleting_projects: HashMap<u64, String>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            projects: Vec::new(),
            draft_projects: Vec::new(),
            tabs: Vec::new(),
            active: None,
            column_widths: HashMap::new(),
            hidden_projects: HashSet::new(),
            last_project_id: LEGACY_PROJECT,
            deleting_projects: HashMap::new(),
        }
    }
}

impl Registry {
    fn load(path: &Path) -> Result<Self, String> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.to_string()),
        };
        let mut registry: Self =
            serde_json::from_slice(&data).map_err(|error| error.to_string())?;
        let projects: HashSet<_> = registry.projects.iter().map(|project| project.id).collect();
        let drafts: HashSet<_> = registry
            .draft_projects
            .iter()
            .map(|project| project.id)
            .collect();
        let tabs: HashSet<_> = registry.tabs.iter().copied().collect();
        if registry.version != 1
            || projects.len() != registry.projects.len()
            || drafts.len() != registry.draft_projects.len()
            || drafts.contains(&LEGACY_PROJECT)
            || !drafts.is_disjoint(&projects)
            || drafts
                .iter()
                .any(|id| registry.deleting_projects.contains_key(id))
            || tabs.len() != registry.tabs.len()
            || !tabs.is_subset(&projects)
            || !registry.hidden_projects.is_subset(&projects)
            || registry
                .deleting_projects
                .keys()
                .any(|id| projects.contains(id))
            || registry.active.is_some_and(|id| !tabs.contains(&id))
        {
            return Err("Invalid desktop project registry".into());
        }
        registry.last_project_id = projects
            .into_iter()
            .chain(drafts)
            .chain(registry.deleting_projects.keys().copied())
            .max()
            .unwrap_or(LEGACY_PROJECT)
            .max(registry.last_project_id);
        Ok(registry)
    }

    fn saved_snapshot(&self) -> Self {
        let mut registry = self.clone();
        registry
            .draft_projects
            .extend(registry.projects.extract_if(.., |project| project.draft));
        let saved: HashSet<_> = registry.projects.iter().map(|project| project.id).collect();
        registry.tabs.retain(|id| saved.contains(id));
        registry.column_widths.retain(|id, _| saved.contains(id));
        registry.hidden_projects.retain(|id| saved.contains(id));
        if registry.active.is_some_and(|id| !saved.contains(&id)) {
            registry.active = registry.tabs.last().copied();
        }
        registry
    }

    fn recover_legacy(&mut self, has_data: bool) {
        if self.deleting_projects.contains_key(&LEGACY_PROJECT) {
            return;
        }
        if has_data {
            if let Some(project) = self
                .projects
                .iter_mut()
                .find(|project| project.id == LEGACY_PROJECT)
            {
                project.name = "Saved workspace".into();
            } else {
                self.projects.insert(
                    0,
                    Project {
                        id: LEGACY_PROJECT,
                        name: "Saved workspace".into(),
                        website: String::new(),
                        draft: false,
                        saved_activity: true,
                        crawl_settings: None,
                    },
                );
            }
        } else {
            self.projects.retain(|project| project.id != LEGACY_PROJECT);
            self.hidden_projects.remove(&LEGACY_PROJECT);
            self.tabs.retain(|id| *id != LEGACY_PROJECT);
            if self.active == Some(LEGACY_PROJECT) {
                self.active = self.tabs.last().copied();
            }
        }
    }
}

struct RegistryWrite {
    revision: u64,
    registry: Registry,
}

struct RegistryWriter {
    pending: Option<Sender<RegistryWrite>>,
    replies: Receiver<(u64, Result<(), String>)>,
    thread: Option<JoinHandle<()>>,
}

impl RegistryWriter {
    fn start(directory: PathBuf, wake: Waker) -> io::Result<Self> {
        let (pending, requests) = mpsc::channel::<RegistryWrite>();
        let (finished, replies) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("spidey-projects".into())
            .spawn(move || {
                while let Ok(first) = requests.recv() {
                    let job = requests.try_iter().last().unwrap_or(first);
                    let result = ProjectStore::write(&directory, &job.registry);
                    let _ = finished.send((job.revision, result));
                    wake();
                }
            })?;
        Ok(Self {
            pending: Some(pending),
            replies,
            thread: Some(thread),
        })
    }

    fn save(&self, job: RegistryWrite) -> Result<(), String> {
        self.pending
            .as_ref()
            .unwrap()
            .send(job)
            .map_err(|_| "The project storage worker is unavailable.".into())
    }
}

impl Drop for RegistryWriter {
    fn drop(&mut self) {
        // Flush the latest requested state before releasing the profile lock.
        drop(self.pending.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ProjectStore {
    directory: PathBuf,
    writer: RegistryWriter,
    _lock: File,
}

impl ProjectStore {
    fn open(directory: PathBuf, wake: Waker) -> Result<Self, String> {
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let directory = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("projects.lock"))
            .map_err(|error| error.to_string())?;
        lock.try_lock().map_err(|error| error.to_string())?;
        let writer =
            RegistryWriter::start(directory.clone(), wake).map_err(|error| error.to_string())?;
        Ok(Self {
            directory,
            writer,
            _lock: lock,
        })
    }

    fn registry(&self) -> PathBuf {
        self.directory.join("projects.json")
    }

    fn write(directory: &Path, registry: &Registry) -> Result<(), String> {
        let temporary = directory.join(".projects.json.tmp");
        let data = serde_json::to_vec_pretty(&registry.saved_snapshot())
            .map_err(|error| error.to_string())?;
        let result = (|| -> io::Result<()> {
            let mut file = File::create(&temporary)?;
            file.write_all(&data)?;
            file.sync_all()?;
            // Release the file handle before replacing the registry on Windows.
            drop(file);
            fs::rename(&temporary, directory.join("projects.json"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result.map_err(|error| error.to_string())
    }

    fn database(&self, id: u64) -> PathBuf {
        workspace_database(&self.directory, id)
    }
}

fn workspace_database(directory: &Path, id: u64) -> PathBuf {
    if id == LEGACY_PROJECT {
        directory.join("spider.sqlite")
    } else {
        directory
            .join("projects")
            .join(id.to_string())
            .join("spider.sqlite")
    }
}

fn workspace_files_exist(database: &Path) -> bool {
    [database.to_owned(), database.with_extension("views.json")]
        .iter()
        .any(|path| !matches!(fs::metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound))
}

fn workspace_is_empty(database: &Path) -> bool {
    !workspace_files_exist(database)
        || engine::command()
            .arg("--workspace-has-data")
            .arg(database)
            .output()
            .is_ok_and(|output| output.status.success() && output.stdout == b"false\n")
}

fn clear_empty_project(database: &Path, id: u64) -> bool {
    let entries = match fs::read_dir(database.parent().expect("project database directory")) {
        Ok(entries) => entries,
        Err(error) => return error.kind() == io::ErrorKind::NotFound,
    };
    entries.into_iter().all(|entry| {
        entry.is_ok_and(|entry| {
            matches!(
                entry.file_name().to_str(),
                Some(
                    "spider.sqlite"
                        | "spider.sqlite-wal"
                        | "spider.sqlite-shm"
                        | "spider.sqlite-journal"
                        | "spider.lock"
                        | "spider.views.json"
                )
            )
        })
    }) && delete_workspace_files(database, id).is_ok()
}

fn recover_workspaces(mut registry: Registry, directory: &Path, check_legacy: bool) -> Registry {
    if check_legacy {
        registry.recover_legacy(!workspace_is_empty(&workspace_database(
            directory,
            LEGACY_PROJECT,
        )));
    }
    let mut remaining_drafts = Vec::new();
    let mut discard_empty = |project: &Project| {
        let database = workspace_database(directory, project.id);
        if project.crawl_settings.is_some() || !workspace_is_empty(&database) {
            return false;
        }
        if !clear_empty_project(&database, project.id) {
            remaining_drafts.push(project.clone());
        }
        true
    };
    registry.projects.retain(|project| {
        project.id == LEGACY_PROJECT
            || !project.website.is_empty()
            || project.saved_activity
            || !discard_empty(project)
    });
    for mut project in mem::take(&mut registry.draft_projects) {
        // A crawl or saved item may have committed just before an unclean exit.
        if !discard_empty(&project) {
            project.saved_activity = true;
            registry.projects.push(project);
        }
    }
    registry.draft_projects = remaining_drafts;
    registry.saved_snapshot()
}

fn delete_workspace_files(database: &Path, id: u64) -> io::Result<()> {
    let lock_path = database.with_extension("lock");
    // Refuse to remove a workspace that a separate native process still owns.
    let _lock = match OpenOptions::new().read(true).write(true).open(&lock_path) {
        Ok(lock) => {
            lock.try_lock().map_err(io::Error::from)?;
            Some(lock)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if id != LEGACY_PROJECT {
        let directory = database.parent().expect("workspace database directory");
        return ignore_missing(fs::remove_dir_all(directory));
    }
    for path in [
        database.to_owned(),
        database.with_extension("sqlite-wal"),
        database.with_extension("sqlite-shm"),
        database.with_extension("sqlite-journal"),
        database.with_extension("views.json"),
        lock_path,
    ] {
        ignore_missing(fs::remove_file(path))?;
    }
    Ok(())
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    })
}

struct PendingRegistry {
    registry: Registry,
    completion: RegistryCompletion,
}

enum RegistryCompletion {
    OpenEmptyWorkspace,
    StartCrawl(Value),
    OpenSite(String),
    RestoreHome(String),
    DeleteWorkspace(u64),
    SaveCrawlSettings,
    SaveActivity,
}

struct WorkspaceDeletion {
    id: u64,
    files: Receiver<Result<(), String>>,
    files_result: Option<Result<(), String>>,
    cache_result: Option<Result<(), String>>,
}

#[derive(Default)]
pub struct Projects {
    registry: Registry,
    store: Option<ProjectStore>,
    workspace_probe: Option<(Registry, Receiver<Registry>)>,
    sessions: HashMap<u64, ProjectWorkspace>,
    favicons: Option<ProjectFavicons>,
    wake: Option<Waker>,
    reveal_tab: Option<u64>,
    revision: u64,
    pending_registry: Option<PendingRegistry>,
    deletion_queue: Vec<u64>,
    deletion: Option<WorkspaceDeletion>,
    pub delete_project: Option<u64>,
    pub storage_error: Option<String>,
    pub website: TextEdit,
    pub cleanup_project: Option<u64>,
    cache_clears: HashMap<u64, bool>,
}

impl Projects {
    pub(super) fn wake_window(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    pub fn active(&self) -> Option<u64> {
        self.registry.active
    }

    pub fn tabs(&self) -> &[u64] {
        &self.registry.tabs
    }

    pub fn opening_empty_workspace(&self) -> Option<u64> {
        self.pending_registry
            .as_ref()
            .filter(|pending| matches!(pending.completion, RegistryCompletion::OpenEmptyWorkspace))
            .and_then(|pending| pending.registry.active)
    }

    pub(super) fn unnamed_project(&self) -> Option<u64> {
        self.active().filter(|&id| {
            self.project(id).is_some_and(|project| {
                id != LEGACY_PROJECT && (project.website.is_empty() || project.draft)
            })
        })
    }

    pub(super) fn draft_active(&self) -> bool {
        self.active()
            .and_then(|id| self.project(id))
            .is_some_and(|project| project.draft)
    }

    pub(super) fn wake(&self) -> Option<Waker> {
        self.wake.clone()
    }

    pub fn list(&self) -> &[Project] {
        &self.registry.projects
    }

    pub fn favicon(&self, id: u64) -> Option<&rune::Pixels> {
        self.favicons.as_ref()?.get(id)
    }

    pub fn can_manage(&self) -> bool {
        self.store.is_some()
            && self.workspace_probe.is_none()
            && self.pending_registry.is_none()
            && self.deletion.is_none()
    }

    pub fn cleanup_pending(&self, id: u64) -> bool {
        self.cache_clears.contains_key(&id)
            || self
                .sessions
                .get(&id)
                .is_some_and(|session| session.home_cleanup.is_some())
    }

    fn project(&self, id: u64) -> Option<&Project> {
        self.list().iter().find(|project| project.id == id)
    }

    pub fn home_visible(&self, id: u64) -> bool {
        !self.registry.hidden_projects.contains(&id)
            && self.project(id).is_some_and(|project| !project.draft)
    }

    pub fn is_hidden(&self, id: u64) -> bool {
        self.registry.hidden_projects.contains(&id)
    }

    pub fn opening_site(&self) -> bool {
        self.pending_registry
            .as_ref()
            .is_some_and(|pending| matches!(pending.completion, RegistryCompletion::OpenSite(_)))
    }

    pub fn home_cleanup_message(&self) -> Option<&'static str> {
        if self
            .cache_clears
            .values()
            .any(|cleared_crawls| *cleared_crawls)
            || self
                .sessions
                .values()
                .any(|session| session.home_cleanup.is_some())
        {
            Some("Clearing crawl data and cache…")
        } else if !self.cache_clears.is_empty() {
            Some("Clearing workspace cache…")
        } else {
            None
        }
    }

    pub fn deleting_workspace(&self) -> bool {
        self.deletion.is_some()
            || self.pending_registry.as_ref().is_some_and(|pending| {
                matches!(pending.completion, RegistryCompletion::DeleteWorkspace(_))
            })
    }

    fn queue_save(&mut self, registry: &Registry) -> bool {
        if self.pending_registry.is_some() || self.deletion.is_some() {
            return false;
        }
        let Some(store) = &self.store else {
            return false;
        };
        let revision = self.revision + 1;
        let job = RegistryWrite {
            revision,
            registry: registry.clone(),
        };
        if let Err(error) = store.writer.save(job) {
            self.storage_error = Some(format!("Could not save projects. {error}"));
            return false;
        }
        self.revision = revision;
        true
    }
}

pub(super) fn website_url(input: &str) -> Result<Url, &'static str> {
    let input = input.trim();
    if input.len() > 8192 || input.starts_with('/') || input.chars().any(char::is_whitespace) {
        return Err("Enter a valid website URL.");
    }
    let explicit_scheme = input.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    });
    let mut url = if explicit_scheme {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    }
    .map_err(|_| "Enter a valid website URL.")?;
    if !explicit_scheme && is_loopback(&url) {
        // Reparse so an explicit :443 survives the change in the default scheme.
        url = Url::parse(&format!("http://{input}")).map_err(|_| "Enter a valid website URL.")?;
    }
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Enter an HTTP or HTTPS website URL without credentials.");
    }
    url.set_fragment(None);
    Ok(url)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(host)) => host.trim_end_matches('.') == "localhost",
        Some(Host::Ipv4(host)) => host.is_loopback(),
        Some(Host::Ipv6(host)) => {
            host.is_loopback() || host.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
        }
        None => false,
    }
}

fn site_key(url: &Url) -> (&str, Option<u16>) {
    (
        url.host_str().unwrap_or("").trim_end_matches('.'),
        if is_loopback(url) {
            url.port_or_known_default()
        } else {
            url.port()
        },
    )
}

fn site_name(url: &Url) -> String {
    let (host, port) = site_key(url);
    match port {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{site_key, website_url};

    #[test]
    fn loopback_defaults_to_http_and_preserves_explicit_ports_and_schemes() {
        for (input, expected) in [
            ("localhost:3000/path#section", "http://localhost:3000/path"),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("[::1]:8080", "http://[::1]:8080/"),
            ("localhost:443", "http://localhost:443/"),
            ("https://localhost:3443", "https://localhost:3443/"),
            ("example.com", "https://example.com/"),
        ] {
            assert_eq!(website_url(input).unwrap().as_str(), expected);
        }
        assert_ne!(
            site_key(&website_url("localhost").unwrap()),
            site_key(&website_url("https://localhost").unwrap()),
        );
    }
}

impl Workspace {
    pub fn setup(&mut self, wake: Waker) {
        if self.ready {
            return;
        }
        let store = match engine::data_directory().and_then(|path| ProjectStore::open(path, wake.clone())) {
            Ok(store) => store,
            Err(error) => {
                self.projects.storage_error = Some(format!(
                    "Could not open the desktop project directory. {error}"
                ));
                return;
            }
        };
        let mut registry = match Registry::load(&store.registry()) {
            Ok(registry) => registry,
            Err(error) => {
                self.projects.storage_error =
                    Some(format!("Could not load desktop projects. {error}"));
                return;
            }
        };
        let directory = store.directory.clone();
        let check_legacy = registry
            .projects
            .iter()
            .find(|project| project.id == LEGACY_PROJECT)
            .is_none_or(|project| project.website.is_empty());
        let has_legacy_files =
            check_legacy && workspace_files_exist(&store.database(LEGACY_PROJECT));
        if check_legacy && !has_legacy_files {
            registry.recover_legacy(false);
        }
        self.projects.store = Some(store);
        self.projects.wake = Some(wake.clone());
        if has_legacy_files
            || !registry.draft_projects.is_empty()
            || registry.projects.iter().any(|project| {
                project.id != LEGACY_PROJECT
                    && project.website.is_empty()
                    && !project.saved_activity
                    && project.crawl_settings.is_none()
            })
        {
            let (sender, receiver) = mpsc::channel();
            let recovered = registry.clone();
            if thread::Builder::new()
                .name("spidey-recover-workspaces".into())
                .spawn(move || {
                    let _ =
                        sender.send(recover_workspaces(recovered, &directory, has_legacy_files));
                    wake();
                })
                .is_ok()
            {
                if has_legacy_files {
                    registry.recover_legacy(true);
                }
                self.projects.workspace_probe = Some((registry, receiver));
                return;
            }
            if has_legacy_files {
                registry.recover_legacy(true);
            }
        }
        self.finish_project_setup(registry);
    }

    fn finish_project_setup(&mut self, registry: Registry) {
        let Some(store) = &self.projects.store else {
            return;
        };
        let Some(wake) = self.projects.wake.clone() else {
            return;
        };
        if let Ok(mut favicons) =
            ProjectFavicons::start(store.directory.join("favicons"), wake.clone())
        {
            let active = registry.active;
            if let Some(project) = registry
                .projects
                .iter()
                .find(|project| Some(project.id) == active)
            {
                favicons.request(project.id, &project.website);
            }
            for project in registry
                .projects
                .iter()
                .filter(|project| Some(project.id) != active)
            {
                favicons.request(project.id, &project.website);
            }
            self.projects.favicons = Some(favicons);
        }
        self.projects.deletion_queue = registry.deleting_projects.keys().copied().collect();
        let opening_workspace = self.open_empty_workspace(&registry);
        self.projects.registry = registry;
        if opening_workspace {
            return;
        }
        // Restore the strip on startup. A project engine starts when its tab is first visited.
        if let Some(id) = self.projects.active() {
            self.activate_project(id);
            self.projects.reveal_tab = Some(id);
        }
    }

    fn open_empty_workspace(&mut self, registry: &Registry) -> bool {
        registry.projects.is_empty()
            && registry.deleting_projects.is_empty()
            && self.queue_blank_workspace(registry.clone())
    }

    fn queue_blank_workspace(&mut self, mut registry: Registry) -> bool {
        let Some(id) = registry.last_project_id.checked_add(1) else {
            self.notify(true, "Could not allocate a project ID.");
            return false;
        };
        registry.last_project_id = id;
        registry.projects.push(Project {
            id,
            name: "Workspace".into(),
            website: String::new(),
            draft: true,
            saved_activity: false,
            crawl_settings: None,
        });
        registry.tabs.push(id);
        registry.active = Some(id);
        if !self.projects.queue_save(&registry) {
            return false;
        }
        self.projects.pending_registry = Some(PendingRegistry {
            registry,
            completion: RegistryCompletion::OpenEmptyWorkspace,
        });
        true
    }

    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        let recovery = self
            .projects
            .workspace_probe
            .as_ref()
            .and_then(|(_, receiver)| match receiver.try_recv() {
                Ok(registry) => Some(Some(registry)),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(recovered) = recovery
            && let Some((fallback, _)) = self.projects.workspace_probe.take()
        {
            let needs_save = recovered.as_ref().is_some_and(|registry| {
                registry.draft_projects.len() != fallback.draft_projects.len()
                    || !registry
                        .projects
                        .iter()
                        .map(|project| project.id)
                        .eq(fallback.projects.iter().map(|project| project.id))
            });
            let saved = recovered.unwrap_or(fallback);
            self.finish_project_setup(saved);
            if needs_save && self.projects.pending_registry.is_none() {
                self.projects.queue_save(&self.projects.registry.clone());
            }
            changed = true;
        }
        let reply = self
            .projects
            .store
            .as_ref()
            .and_then(|store| store.writer.replies.try_iter().last());
        if let Some((_, result)) = reply.filter(|(revision, _)| *revision == self.projects.revision)
        {
            let succeeded = result.is_ok();
            let error = result
                .err()
                .map(|error| format!("Could not save projects. {error}"));
            changed |= self.projects.storage_error != error;
            self.projects.storage_error = error;
            if let Some(pending) = self.projects.pending_registry.take() {
                if succeeded {
                    let typed_url = (self.projects.active().is_none()
                        && matches!(pending.completion, RegistryCompletion::OpenEmptyWorkspace))
                    .then(|| mem::take(&mut self.work.url));
                    self.apply_registry(pending.registry);
                    match pending.completion {
                        RegistryCompletion::OpenEmptyWorkspace => {
                            if let Some(url) = typed_url {
                                self.work.url = url;
                            }
                            tx.focus_when_shown("website", false);
                        }
                        RegistryCompletion::StartCrawl(payload) => {
                            self.send(Request::Control, "crawl.start", payload);
                        }
                        RegistryCompletion::OpenSite(address) => self.finish_opening_site(&address),
                        RegistryCompletion::RestoreHome(name) => {
                            self.notify(false, format!("Restored {name} to Home."));
                        }
                        RegistryCompletion::DeleteWorkspace(id) => {
                            self.projects.deletion_queue.push(id);
                        }
                        RegistryCompletion::SaveCrawlSettings => {
                            if let Some(wake) = self.projects.wake.clone() {
                                self.start_engine(wake);
                            }
                            self.notify(false, "Crawl settings saved.");
                        }
                        RegistryCompletion::SaveActivity => {}
                    }
                }
                changed = true;
            }
        }
        let foreground = self.projects.active().is_some();
        if let Some(id) = self.projects.reveal_tab.take() {
            tx.scroll_into_view(format!("project-tab-item-{id}"));
        }
        let received = self.poll_project(now, tx, foreground);
        changed |= received;
        if let Some(id) = self.projects.active()
            && matches!(self.work.home_cleanup, Some(HomeCleanup::Finished(_)))
            && let Some(HomeCleanup::Finished(result)) = self.work.home_cleanup.take()
        {
            self.report_home_cleanup(id, result);
        }
        if received
            && self.projects.active() == Some(LEGACY_PROJECT)
            && let Some(favicons) = self.projects.favicons.as_mut()
        {
            favicons.request(LEGACY_PROJECT, field(&self.work.crawl, "seedUrl"));
        }
        if let Some(favicons) = self.projects.favicons.as_mut() {
            let (icons_changed, cleared) = favicons.poll();
            changed |= icons_changed || !cleared.is_empty();
            for (id, result) in cleared {
                if let Some(deletion) = &mut self.projects.deletion
                    && deletion.id == id
                {
                    deletion.cache_result = Some(result.map_err(|error| error.to_string()));
                    continue;
                }
                let cleared_crawls = self.projects.cache_clears.remove(&id).unwrap_or(false);
                self.report_cache_cleanup(
                    id,
                    cleared_crawls,
                    result.map_err(|error| error.to_string()),
                );
            }
        }
        if foreground
            && self.results.len() > 0
            && let Some(y) = self.results.restore_y.take()
        {
            tx.scroll_to_y("table-rows", y);
        }
        // Reuse the regular reply handler for every project. Background replies may
        // update crawl state, but focus and scrolling belong to the visible tab.
        let mut sessions = mem::take(&mut self.projects.sessions);
        for (&id, project) in &mut sessions {
            if project.engine.is_none() {
                continue;
            }
            let previous_status = field(&project.crawl, "state").to_owned();
            mem::swap(&mut self.work, project);
            let received = self.poll_project(now, &mut Tx::default(), false);
            if received && (!foreground || field(&self.work.crawl, "state") != previous_status) {
                changed = true;
            }
            if matches!(self.work.home_cleanup, Some(HomeCleanup::Finished(_)))
                && let Some(HomeCleanup::Finished(result)) = self.work.home_cleanup.take()
            {
                self.report_home_cleanup(id, result);
                changed = true;
            }
            mem::swap(&mut self.work, project);
        }
        self.projects.sessions = sessions;
        changed |= self.save_workspace_activity();
        changed | self.poll_workspace_deletion() | self.poll_toasts(now, tx)
    }

    pub fn project_status(&self, id: u64) -> (&str, u64) {
        let project = if self.projects.active() == Some(id) {
            Some(&self.work)
        } else {
            self.projects.sessions.get(&id)
        };
        project.map_or(("idle", 0), |project| {
            let status = field(&project.crawl, "state");
            let completed = project.crawl["progress"]["completed"].as_u64().unwrap_or(0);
            (status, completed)
        })
    }

    fn save_workspace_activity(&mut self) -> bool {
        if !self.projects.can_manage() || self.projects.storage_error.is_some() {
            return false;
        }
        let activity = |project: &Project| {
            project.draft
                && if self.projects.active() == Some(project.id) {
                    self.work.has_activity
                } else {
                    self.projects
                        .sessions
                        .get(&project.id)
                        .is_some_and(|work| work.has_activity)
                }
        };
        if !self.projects.list().iter().any(&activity) {
            return false;
        }
        let mut registry = self.projects.registry.clone();
        for project in registry
            .projects
            .iter_mut()
            .filter(|project| activity(project))
        {
            project.draft = false;
            project.saved_activity = true;
        }
        if self.projects.queue_save(&registry) {
            self.projects.pending_registry = Some(PendingRegistry {
                registry,
                completion: RegistryCompletion::SaveActivity,
            });
        }
        true
    }

    pub fn clear_home_cache(&mut self, id: u64) {
        self.queue_cache_cleanup(id, false);
    }

    pub fn restore_hidden_workspace(&mut self, id: u64) {
        if !self.projects.can_manage()
            || self.projects.active().is_some()
            || !self.projects.is_hidden(id)
            || self.projects.cleanup_pending(id)
        {
            return;
        }
        let Some(project) = self.projects.project(id) else {
            return;
        };
        let name = project.name.clone();
        let mut registry = self.projects.registry.clone();
        registry.hidden_projects.remove(&id);
        if self.projects.queue_save(&registry) {
            self.projects.pending_registry = Some(PendingRegistry {
                registry,
                completion: RegistryCompletion::RestoreHome(name),
            });
        }
    }

    pub fn dismiss_workspace_deletion(&mut self) {
        self.projects.delete_project = None;
    }

    pub fn confirm_workspace_deletion(&mut self) {
        let Some(id) = self.projects.delete_project.take() else {
            return;
        };
        if !self.projects.can_manage()
            || self.projects.active().is_some()
            || self.projects.cleanup_pending(id)
        {
            return;
        }
        let Some(project) = self.projects.project(id) else {
            return;
        };
        let mut registry = self.projects.registry.clone();
        registry.projects.retain(|project| project.id != id);
        registry.tabs.retain(|tab| *tab != id);
        registry.column_widths.remove(&id);
        registry.hidden_projects.remove(&id);
        registry.deleting_projects.insert(id, project.name.clone());
        // Commit the deletion before touching files so a restart can finish it safely.
        if self.projects.queue_save(&registry) {
            self.projects.pending_registry = Some(PendingRegistry {
                registry,
                completion: RegistryCompletion::DeleteWorkspace(id),
            });
        }
    }

    fn poll_workspace_deletion(&mut self) -> bool {
        if let Some(deletion) = &mut self.projects.deletion {
            if deletion.files_result.is_none() {
                deletion.files_result = match deletion.files.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err("Workspace storage worker stopped.".into()))
                    }
                    Err(mpsc::TryRecvError::Empty) => None,
                };
            }
            if deletion.files_result.is_none() || deletion.cache_result.is_none() {
                return false;
            }
            let deletion = self.projects.deletion.take().unwrap();
            let id = deletion.id;
            let name = self.projects.registry.deleting_projects[&id].clone();
            match deletion
                .files_result
                .unwrap()
                .and(deletion.cache_result.unwrap())
            {
                Ok(()) => {
                    let mut registry = self.projects.registry.clone();
                    registry.deleting_projects.remove(&id);
                    if !self.open_empty_workspace(&registry) && self.projects.queue_save(&registry)
                    {
                        self.projects.registry = registry;
                    }
                    self.notify(false, format!("Deleted {name} and its saved data."));
                }
                Err(error) => self.notify(
                    true,
                    format!(
                        "Could not finish deleting {name}. Spidey will retry on restart. {error}"
                    ),
                ),
            }
            return true;
        }
        if self.projects.pending_registry.is_some() {
            return false;
        }
        let Some(store) = &self.projects.store else {
            return false;
        };
        let Some(id) = self.projects.deletion_queue.pop() else {
            return false;
        };
        let database = store.database(id);
        let cache = store.directory.join("favicons").join(format!("{id}.icon"));
        let cache_queued = self
            .projects
            .favicons
            .as_mut()
            .is_some_and(|favicons| favicons.clear(id));
        let engine = self
            .projects
            .sessions
            .remove(&id)
            .and_then(|session| session.engine);
        let Some(wake) = self.projects.wake.clone() else {
            return false;
        };
        let (send, files) = mpsc::channel();
        let result = thread::Builder::new()
            .name("spidey-delete-workspace".into())
            .spawn(move || {
                if let Some(engine) = engine {
                    engine.shutdown();
                }
                let result =
                    delete_workspace_files(&database, id).map_err(|error| error.to_string());
                let cache_result = if cache_queued {
                    Ok(())
                } else {
                    ignore_missing(fs::remove_file(cache))
                };
                let _ = send.send(result.and(cache_result.map_err(|error| error.to_string())));
                wake();
            });
        self.projects.deletion = Some(WorkspaceDeletion {
            id,
            files,
            files_result: result.err().map(|error| Err(error.to_string())),
            cache_result: (!cache_queued).then_some(Ok(())),
        });
        true
    }

    pub fn dismiss_home_cleanup(&mut self) {
        self.projects.cleanup_project = None;
    }

    pub fn confirm_home_cleanup(&mut self) {
        let Some(id) = self.projects.cleanup_project.take() else {
            return;
        };
        if self.projects.active().is_some()
            || self.projects.project(id).is_none()
            || self.projects.cleanup_pending(id)
        {
            return;
        }
        let home = mem::take(&mut self.work);
        self.activate_project(id);
        if self.engine.is_none() {
            self.work = home;
            self.report_home_cleanup(id, Err("Could not open the crawl engine.".into()));
            return;
        }
        self.work.home_cleanup = Some(HomeCleanup::Waiting);
        self.clear_home_crawls();
        if matches!(self.work.home_cleanup, Some(HomeCleanup::Finished(_)))
            && let Some(HomeCleanup::Finished(result)) = self.work.home_cleanup.take()
        {
            self.report_home_cleanup(id, result);
        }
        let session = mem::replace(&mut self.work, home);
        self.projects.sessions.insert(id, session);
    }

    fn report_home_cleanup(&mut self, id: u64, result: Result<(), String>) {
        match result {
            Ok(()) => self.queue_cache_cleanup(id, true),
            Err(error) => self.notify(true, error),
        }
    }

    fn queue_cache_cleanup(&mut self, id: u64, cleared_crawls: bool) {
        if self
            .projects
            .favicons
            .as_mut()
            .is_some_and(|favicons| favicons.clear(id))
        {
            self.projects.cache_clears.insert(id, cleared_crawls);
        } else {
            self.report_cache_cleanup(
                id,
                cleared_crawls,
                Err("Cache worker is unavailable.".into()),
            );
        }
    }

    fn report_cache_cleanup(&mut self, id: u64, cleared_crawls: bool, result: Result<(), String>) {
        let name = self
            .projects
            .project(id)
            .map(|project| project.name.as_str())
            .unwrap_or("workspace");
        let (error, message) = match (cleared_crawls, result) {
            (true, Ok(())) => (false, format!("Cleared crawl data and cache for {name}.")),
            (false, Ok(())) => (false, format!("Cleared cache for {name}.")),
            (true, Err(error)) => (
                true,
                format!("Crawl data cleared. Could not clear the cache for {name}. {error}"),
            ),
            (false, Err(error)) => (
                true,
                format!("Could not clear the cache for {name}. {error}"),
            ),
        };
        self.notify(error, message);
    }

    pub fn active_project(&self) -> Option<&Project> {
        self.projects
            .active()
            .and_then(|id| self.projects.project(id))
    }

    pub(super) fn start_crawl(&mut self, address: &Url, payload: Value) {
        let Some(id) = self.projects.unnamed_project() else {
            self.send(Request::Control, "crawl.start", payload);
            return;
        };
        let mut registry = self.projects.registry.clone();
        let project = registry
            .projects
            .iter_mut()
            .find(|project| project.id == id)
            .expect("active workspace");
        project.name = site_name(address);
        project.website = address.as_str().into();
        if self.projects.queue_save(&registry) {
            self.projects.pending_registry = Some(PendingRegistry {
                registry,
                completion: RegistryCompletion::StartCrawl(payload),
            });
        }
    }

    pub fn can_save_crawl_settings(&self) -> bool {
        self.projects.can_manage() && self.active_project().is_some()
    }

    pub fn save_crawl_settings(&mut self) {
        if !self.can_save_crawl_settings() {
            return;
        }
        let settings = CrawlSettings {
            robots: self.robots.into(),
            javascript_rendering: self.javascript_rendering,
            user_agent: self.user_agent.text.trim().into(),
        };
        let id = self.projects.active().expect("active workspace");
        let mut registry = self.projects.registry.clone();
        let project = registry
            .projects
            .iter_mut()
            .find(|project| project.id == id)
            .expect("active workspace");
        project.crawl_settings = Some(settings);
        project.draft = false;
        project.saved_activity = true;
        if self.projects.queue_save(&registry) {
            self.projects.pending_registry = Some(PendingRegistry {
                registry,
                completion: RegistryCompletion::SaveCrawlSettings,
            });
        }
    }

    fn park_project(&mut self) {
        if let Some(active) = self.projects.active() {
            self.work.menu = false;
            self.work.group_menu = false;
            self.work.filter_menu = false;
            self.work.column_menu = false;
            self.work.features.saved_open = false;
            self.work.delete_crawl = None;
            if self.work.refresh_at.take().is_some() {
                self.mark_background_results_dirty();
            }
            self.projects
                .sessions
                .insert(active, mem::take(&mut self.work));
        }
    }

    fn activate_project(&mut self, id: u64) {
        if let Some(session) = self.projects.sessions.remove(&id) {
            self.work = session;
            if self.work.engine.is_none()
                && !self.projects.draft_active()
                && let Some(wake) = self.projects.wake.clone()
            {
                self.start_engine(wake);
            }
            self.resume_results();
            self.refresh_issue_groups();
            return;
        }
        let Some(project) = self.projects.project(id) else {
            return;
        };
        let Some(store) = &self.projects.store else {
            return;
        };
        let draft = project.draft;
        let mut work = ProjectWorkspace {
            database: store.database(id),
            url: TextEdit::new(&project.website),
            column_widths: self
                .projects
                .registry
                .column_widths
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            ..ProjectWorkspace::default()
        };
        if let Some(settings) = &project.crawl_settings {
            work.robots = robots_policy(&settings.robots);
            work.javascript_rendering = cfg!(target_os = "macos") && settings.javascript_rendering;
            work.user_agent = TextEdit::new(&settings.user_agent);
            work.agent_loaded = true;
        }
        self.work = work;
        if !draft && let Some(wake) = self.projects.wake.clone() {
            self.start_engine(wake);
        }
    }

    fn navigate_projects(&mut self, registry: Registry) -> bool {
        if !self.projects.queue_save(&registry) {
            return false;
        }
        self.apply_registry(registry);
        true
    }

    fn apply_registry(&mut self, registry: Registry) {
        let previous = self.projects.active();
        let active = registry.active;
        if previous != active {
            self.park_project();
            self.projects.cleanup_project = None;
        }
        self.projects.registry = registry;
        if let Some(id) = active
            && let Some(project) = self
                .projects
                .registry
                .projects
                .iter()
                .find(|project| project.id == id && !project.draft)
            && let Some(favicons) = self.projects.favicons.as_mut()
        {
            favicons.request(id, &project.website);
        }
        if previous != active
            && let Some(id) = active
        {
            self.activate_project(id);
            self.projects.reveal_tab = Some(id);
            if let Some(wake) = &self.projects.wake {
                wake();
            }
        }
    }

    pub fn open_project(&mut self, id: u64) {
        if self.projects.active() == Some(id) || self.projects.project(id).is_none() {
            return;
        }
        let mut registry = self.projects.registry.clone();
        if !registry.tabs.contains(&id) {
            registry.tabs.push(id);
        }
        registry.active = Some(id);
        self.navigate_projects(registry);
    }

    pub fn persist_column_widths(&mut self) {
        let Some(id) = self.projects.active() else {
            return;
        };
        let saved_widths = &self.projects.registry.column_widths;
        if saved_widths
            .get(&id)
            .map_or(self.work.column_widths.is_empty(), |widths| {
                *widths == self.work.column_widths
            })
        {
            return;
        }
        let mut registry = self.projects.registry.clone();
        if self.work.column_widths.is_empty() {
            registry.column_widths.remove(&id);
        } else {
            registry
                .column_widths
                .insert(id, self.work.column_widths.clone());
        }
        if self.projects.queue_save(&registry) {
            self.projects.registry = registry;
        }
    }

    pub fn show_projects(&mut self) {
        if self.projects.active().is_some() {
            let mut registry = self.projects.registry.clone();
            registry.active = None;
            self.navigate_projects(registry);
        }
    }

    pub fn close_project(&mut self, id: u64) {
        if let Some(index) = self.projects.tabs().iter().position(|tab| *tab == id) {
            let mut registry = self.projects.registry.clone();
            registry.tabs.remove(index);
            if registry.active == Some(id) {
                registry.active = registry
                    .tabs
                    .get(index)
                    .or_else(|| registry.tabs.last())
                    .copied();
            }
            self.navigate_projects(registry);
        }
    }

    pub fn reorder_project_tab(&mut self, id: u64, offset: isize) {
        let Some(index) = self.projects.tabs().iter().position(|tab| *tab == id) else {
            return;
        };
        let mut registry = self.projects.registry.clone();
        let destination = index
            .saturating_add_signed(offset)
            .min(registry.tabs.len() - 1);
        if destination != index {
            registry.tabs.remove(index);
            registry.tabs.insert(destination, id);
            self.navigate_projects(registry);
        }
    }

    pub fn close_project_tabs(&mut self, id: u64, to_the_right: bool) {
        let Some(index) = self.projects.tabs().iter().position(|tab| *tab == id) else {
            return;
        };
        let mut registry = self.projects.registry.clone();
        if to_the_right {
            registry.tabs.truncate(index + 1);
        } else {
            registry.tabs.retain(|tab| *tab == id);
        }
        if registry
            .active
            .is_some_and(|active| !registry.tabs.contains(&active))
        {
            registry.active = Some(id);
        }
        self.navigate_projects(registry);
    }

    pub fn new_project_tab(&mut self) {
        if self.projects.can_manage() {
            self.queue_blank_workspace(self.projects.registry.clone());
        }
    }

    pub fn open_website(&mut self) {
        if !self.projects.can_manage() {
            return;
        }
        let url = match website_url(&self.projects.website.text) {
            Ok(url) => url,
            Err(error) => {
                self.notify(true, error);
                return;
            }
        };
        let mut registry = self.projects.registry.clone();
        let candidates = registry.projects.iter().rev().filter_map(|project| {
            website_url(&project.website)
                .ok()
                .map(|site| (project.id, site))
        });
        let found = candidates
            .clone()
            .find(|(_, site)| *site == url)
            .or_else(|| {
                candidates
                    .clone()
                    .find(|(_, site)| site_key(site) == site_key(&url))
            });
        let address = url.as_str();
        let new_site = found.is_none();
        let only_project = registry.projects.len() == 1;
        let id = if let Some((id, _)) = found {
            if let Some(project) = registry
                .projects
                .iter_mut()
                .find(|project| project.id == id)
            {
                project.website = address.into();
            }
            id
        } else if let Some(starter) = registry.projects.first_mut().filter(|project| {
            only_project && project.id != LEGACY_PROJECT && project.website.is_empty()
        }) {
            starter.name = site_name(&url);
            starter.website = address.into();
            starter.id
        } else {
            let Some(id) = registry.last_project_id.checked_add(1) else {
                self.notify(true, "Could not allocate a project ID.");
                return;
            };
            registry.last_project_id = id;
            registry.projects.push(Project {
                id,
                name: site_name(&url),
                website: address.into(),
                draft: true,
                saved_activity: false,
                crawl_settings: None,
            });
            id
        };
        if !registry.tabs.contains(&id) {
            registry.tabs.push(id);
        }
        registry.active = Some(id);
        let was_hidden = registry.hidden_projects.remove(&id);
        if new_site || was_hidden {
            // Commit the registry update before opening the tab.
            if self.projects.queue_save(&registry) {
                self.projects.pending_registry = Some(PendingRegistry {
                    registry,
                    completion: RegistryCompletion::OpenSite(address.into()),
                });
            }
        } else if self.navigate_projects(registry) {
            self.finish_opening_site(address);
        }
    }

    fn finish_opening_site(&mut self, address: &str) {
        self.work.url = TextEdit::new(address);
        self.projects.website = TextEdit::new("");
    }

    pub fn cycle_projects(&mut self, backwards: bool) {
        let tabs = self.projects.tabs();
        if tabs.is_empty() {
            return;
        }
        let position = self
            .projects
            .active()
            .and_then(|id| tabs.iter().position(|tab| *tab == id));
        let target = match (position, backwards) {
            (Some(index), true) => index
                .checked_sub(1)
                .and_then(|index| tabs.get(index))
                .copied(),
            (Some(index), false) => tabs.get(index + 1).copied(),
            (None, true) => tabs.last().copied(),
            (None, false) => tabs.first().copied(),
        };
        if let Some(id) = target {
            self.open_project(id);
        } else {
            self.show_projects();
        }
    }

    pub fn fixture_project(&mut self) {
        self.projects.registry.projects.push(Project {
            id: LEGACY_PROJECT,
            name: "example.com".into(),
            website: "https://example.com/".into(),
            draft: false,
            saved_activity: true,
            crawl_settings: None,
        });
        self.projects.registry.tabs = vec![LEGACY_PROJECT];
        self.projects.registry.active = Some(LEGACY_PROJECT);
    }
}
