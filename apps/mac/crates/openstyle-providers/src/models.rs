//! The models on this Mac: which ones are there, and their downloads. A download only adds files.
//! It goes into the folders that the Electron app and the Hugging Face tools share, so a cancel
//! removes its own unfinished file and nothing else.

use crate::{
    data::{CoreMlModel, DATA},
    http::Error,
    js,
    local::Programs,
    speech,
    worker::Managed,
};
use reqwest::{Client, Response, Url, header::CONTENT_TYPE, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Write,
    net::Ipv4Addr,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime},
};
use tempfile::NamedTempFile;
use url::Host;

/// The most redirects of one file.
const HOPS: usize = 5;
/// Room that stays free on the disk.
const SPARE: u64 = 256 << 20;
/// The Electron app reads and writes this file too.
const MANIFEST: &str = "openstyle-expected-files.json";
const PART: &str = ".openstyle-part-";
/// The files that mlx-lm loads.
const LLM_FILES: [&str; 9] = [
    "*.json",
    "model*.safetensors",
    "*.py",
    "tokenizer.model",
    "*.tiktoken",
    "tiktoken.model",
    "*.txt",
    "*.jsonl",
    "*.jinja",
];

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Missing,
    Ready,
    Downloading { done: u64, total: u64, speed: u64 },
    Failed(String),
}

struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    since: Instant,
    /// Held while files get their last place, so a cancel comes before it or after it.
    cancelled: Mutex<bool>,
}

impl Progress {
    fn new() -> Self {
        Self {
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            since: Instant::now(),
            cancelled: Mutex::new(false),
        }
    }

    fn cancelled(&self) -> MutexGuard<'_, bool> {
        self.cancelled.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes something outside the own temporary files, but not after a cancel.
    fn last<T>(&self, change: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let cancelled = self.cancelled();
        match *cancelled {
            true => Err(Error::Answer("The download was cancelled.".into())),
            false => change(),
        }
    }
}

enum Entry {
    Runs(Arc<Progress>, tokio::task::AbortHandle),
    Failed(String),
}

impl Entry {
    /// After it, nothing of this download gets its last place any more.
    fn end(self) {
        if let Self::Runs(progress, work) = self {
            *progress.cancelled() = true;
            work.abort();
        }
    }
}

pub struct Models {
    programs: Programs,
    client: Client,
    entries: Mutex<HashMap<(String, String), Entry>>,
}

/// One file of a repository.
struct File {
    path: String,
    size: u64,
    /// The name of its content in the cache: the SHA-256 of a large file, or the git hash.
    blob: String,
    sha256: Option<String>,
}

/// A repository of Hugging Face.
struct Repo {
    id: String,
    /// `None`: the newest one.
    revision: Option<String>,
    /// The names of the files that the app needs. Empty: all.
    files: Vec<String>,
}

impl Repo {
    fn there(&self, programs: &Programs) -> bool {
        programs.has_version(&self.id, self.revision.as_deref())
    }
}

enum Job {
    /// One file, with its name in the repository.
    Whisper(String, PathBuf),
    Hub(Vec<Repo>),
    CoreMl(&'static CoreMlModel, PathBuf),
}

impl Models {
    pub fn new(programs: Programs) -> Self {
        // This client never has a key, so it can follow the way to the file server. The false one of a
        // test has no TLS.
        let own = programs.hub.as_deref().and_then(|h| Url::parse(h).ok());
        let way = Policy::custom(move |attempt| {
            let test = own
                .as_ref()
                .is_some_and(|o| o.origin() == attempt.url().origin());
            if attempt.previous().len() > HOPS {
                attempt.error("too many redirects")
            } else if test || public(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("not a public address with TLS")
            }
        });
        let client = Client::builder()
            .redirect(way)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build();
        Self {
            programs,
            client: client.expect("a client without files"),
            entries: Mutex::default(),
        }
    }

    pub fn programs(&self) -> &Programs {
        &self.programs
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<(String, String), Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `id`: without its provider. `None`: this app does not have the model.
    pub fn state(&self, provider: &str, id: &str) -> Option<State> {
        let job = self.job(provider, id).ok()?;
        match self.entries().get(&(provider.into(), id.into())) {
            Some(Entry::Failed(text)) => return Some(State::Failed(text.clone())),
            Some(Entry::Runs(p, _)) => {
                let (done, total) = (p.done.load(Relaxed), p.total.load(Relaxed));
                let speed = done as f64 / p.since.elapsed().as_secs_f64().max(0.5);
                return Some(State::Downloading {
                    done: done.min(total),
                    total,
                    speed: speed as u64,
                });
            }
            None => {}
        }
        Some(if self.there(&job) {
            State::Ready
        } else {
            State::Missing
        })
    }

    /// The files of an MLX model are there, also without its program.
    pub fn has_files(&self, provider: &str, id: &str) -> bool {
        match self.job(provider, id) {
            Ok(Job::Hub(repos)) => repos.iter().all(|r| r.there(&self.programs)),
            _ => false,
        }
    }

    fn there(&self, job: &Job) -> bool {
        match job {
            Job::Whisper(file, folder) => {
                let size = std::fs::metadata(folder.join(file)).map(|m| m.len());
                let known = DATA.whisper_models.iter().find(|m| m.file == *file);
                known.is_some_and(|m| size.is_ok_and(|s| s as f64 >= m.card.size as f64 * 0.95))
            }
            // All of them are for MLX, so they need its program too.
            Job::Hub(repos) => {
                (self.programs.has_mlx() || !self.programs.runs_mlx())
                    && repos.iter().all(|r| r.there(&self.programs))
            }
            Job::CoreMl(model, folder) => speech::coreml_there(model, folder),
        }
    }

    fn job(&self, provider: &str, id: &str) -> Result<Job, Error> {
        let unknown = || Error::Setup(format!("Unknown model {id}."));
        let folder = |folder: &Option<PathBuf>| {
            let none = || Error::Setup("This build has no folder for these models.".into());
            folder.clone().ok_or_else(none)
        };
        match provider {
            "local-whisper" => {
                let model = DATA.whisper_models.iter().find(|m| m.id == id);
                let file = model.ok_or_else(unknown)?.file.clone();
                Ok(Job::Whisper(file, folder(&self.programs.whisper_models)?))
            }
            "local-mlx" => {
                let all = DATA.asr_models.iter().chain([&DATA.aligner]);
                let model = all.into_iter().find(|m| m.id == id);
                Ok(Job::Hub(vec![Repo {
                    id: model.ok_or_else(unknown)?.hf_id.clone(),
                    revision: None,
                    files: vec![],
                }]))
            }
            "local-mlx-llm" => {
                let model = DATA.llm_models.iter().find(|m| m.id == id);
                let model = model.ok_or_else(unknown)?;
                let repos = [Some(&model.hf_id), model.draft_hf_id.as_ref()];
                let repo = |id: &String| Repo {
                    id: id.clone(),
                    revision: None,
                    files: LLM_FILES.map(Into::into).into(),
                };
                Ok(Job::Hub(repos.into_iter().flatten().map(repo).collect()))
            }
            "local-mlx-embed" | "local-mlx-rerank" => {
                let all = match provider {
                    "local-mlx-embed" => &*DATA.embed_models,
                    _ => std::slice::from_ref(&DATA.rerank_model),
                };
                let model = all.iter().find(|m| m.id == id).ok_or_else(unknown)?;
                Ok(Job::Hub(vec![Repo {
                    id: model.hf_id.clone(),
                    revision: Some(model.revision.clone()),
                    files: model.files.clone(),
                }]))
            }
            "local-coreml" => {
                let model = DATA.coreml_models.iter().find(|m| m.id == id);
                let to = folder(&self.programs.coreml_models)?.join(id);
                Ok(Job::CoreMl(model.ok_or_else(unknown)?, to))
            }
            _ => Err(unknown()),
        }
    }

    /// Starts a download, or does nothing when it runs or when the model is there. Call it inside a
    /// Tokio runtime.
    pub fn download(self: &Arc<Self>, provider: &str, id: &str) -> Result<(), Error> {
        let job = self.job(provider, id)?;
        let key = (provider.to_owned(), id.to_owned());
        let mut entries = self.entries();
        if matches!(entries.get(&key), Some(Entry::Runs(..))) {
            return Ok(());
        }
        entries.remove(&key);
        if self.there(&job) {
            return Ok(());
        }
        if self.programs.offline {
            let text = "Downloads are off on this Mac, because HF_HUB_OFFLINE is set.";
            return Err(Error::Setup(text.into()));
        }
        let progress = Arc::new(Progress::new());
        let (me, own, name) = (self.clone(), progress.clone(), key.clone());
        // The lock is held until the entry is there, so a fast end finds its entry.
        let work = tokio::spawn(async move {
            let result = me.run(&job, &own).await;
            let mut entries = me.entries();
            match entries.get(&name) {
                // A new download of the same model has another progress.
                Some(Entry::Runs(p, _)) if Arc::ptr_eq(p, &own) => {}
                _ => return,
            }
            match result {
                Ok(()) => entries.remove(&name),
                Err(e) => entries.insert(name, Entry::Failed(js::first(&told(&e), 300).into())),
            };
        });
        entries.insert(key, Entry::Runs(progress, work.abort_handle()));
        Ok(())
    }

    /// Ends a download, or forgets its error. False when there was none.
    pub fn cancel(&self, provider: &str, id: &str) -> bool {
        let entry = self.entries().remove(&(provider.into(), id.into()));
        entry.map(Entry::end).is_some()
    }

    pub fn stop(&self) {
        for (_, entry) in self.entries().drain() {
            entry.end();
        }
    }

    async fn run(&self, job: &Job, progress: &Progress) -> Result<(), Error> {
        match job {
            Job::Whisper(file, folder) => {
                let (sha, files) = self
                    .list("ggerganov/whisper.cpp", None, |p| p == file)
                    .await?;
                let known = files.first();
                let known = known.ok_or_else(|| Error::Answer(format!("{file} is not there")))?;
                self.room(folder, known.size, progress)?;
                let repo = "ggerganov/whisper.cpp";
                self.fetch(repo, &sha, known, folder, &folder.join(file), progress)
                    .await
            }
            Job::Hub(repos) => {
                let mut all = vec![];
                for repo in repos.iter().filter(|r| !r.there(&self.programs)) {
                    let wanted = |p: &str| {
                        repo.files.is_empty() || repo.files.iter().any(|glob| fits(glob, p))
                    };
                    let revision = repo.revision.as_deref();
                    all.push((repo, self.list(&repo.id, revision, wanted).await?));
                }
                let hub = self.programs.hub_folder();
                let hub = hub.ok_or_else(|| Error::Setup("There is no model folder.".into()))?;
                let files = all.iter().flat_map(|(_, (_, files))| files);
                self.room(&hub, files.map(|f| f.size).sum(), progress)?;
                let worker = self.programs.worker.as_ref();
                let worker = worker.filter(|w| self.programs.mlx.is_none() && !w.there());
                if let Some(worker) = worker {
                    progress.total.fetch_add(worker.wanted.size, Relaxed);
                }
                for (repo, (sha, files)) in &all {
                    self.snapshot(&hub, repo, sha, files, progress).await?;
                }
                match worker {
                    Some(worker) => self.worker(worker, progress).await,
                    None => Ok(()),
                }
            }
            Job::CoreMl(model, folder) if model.backend == "whispernotes" => {
                self.whispernotes(model, folder, progress).await
            }
            Job::CoreMl(model, folder) => {
                let (sha, files) = self.list(&model.hf_id, None, |p| model.wants(p)).await?;
                let parent = folder.parent().expect("a folder in a folder");
                self.room(parent, files.iter().map(|f| f.size).sum(), progress)?;
                let part = part_folder(parent)?;
                for file in &files {
                    let start = model.subfolder.as_ref().map(|s| format!("{s}/"));
                    let name = start.and_then(|s| file.path.strip_prefix(&s));
                    let to = part.path().join(name.unwrap_or(&file.path));
                    self.fetch(&model.hf_id, &sha, file, part.path(), &to, progress)
                        .await?;
                }
                progress.last(|| finish(model, part, folder))
            }
        }
    }

    /// The program for the MLX models. Its content must be the one that this app knows.
    async fn worker(&self, worker: &Managed, progress: &Progress) -> Result<(), Error> {
        let _alone = worker.installs.lock().await;
        let wanted = &worker.wanted;
        if worker.there() {
            progress.done.fetch_add(wanted.size, Relaxed);
            return Ok(()); // another download brought it
        }
        std::fs::create_dir_all(&worker.folder).map_err(disk)?;
        // Unpacked it is about four times as large.
        let free = rustix::fs::statvfs(&worker.folder).map(|s| s.f_bavail * s.f_frsize);
        if free.is_ok_and(|f| f < wanted.size * 5 + SPARE) {
            let need = (wanted.size * 5 + SPARE) as f64 / 1e9;
            let text = format!(
                "There is not enough room on the disk. Free about {need:.1} GB and try again."
            );
            return Err(Error::Setup(text));
        }
        let file = File {
            path: "The program for the models".into(),
            size: wanted.size,
            blob: wanted.sha256.clone(),
            sha256: Some(wanted.sha256.to_lowercase()),
        };
        let before = progress.done.load(Relaxed);
        if let Some(inside) = &wanted.inside {
            let (from, hash) = (inside.clone(), file.sha256.clone());
            let same = tokio::task::spawn_blocking(move || {
                let (mut own, mut hasher) = (std::fs::File::open(from)?, Sha256::new());
                std::io::copy(&mut own, &mut hasher)?;
                let own = hasher.finalize();
                let own: String = own.iter().map(|b| format!("{b:02x}")).collect();
                Ok::<_, std::io::Error>(hash == Some(own))
            });
            let same = same.await.map_err(|e| Error::Worker(e.to_string()))?;
            if !same.map_err(disk)? {
                let text =
                    "The program for the models in this app is damaged. Install Openstyle again.";
                return Err(Error::Answer(text.into()));
            }
            progress.done.fetch_add(wanted.size, Relaxed);
            return worker.unpack(inside, |change| progress.last(change)).await;
        }
        for wait in [2, 5, 10, 0] {
            match self
                .stream(&wanted.url, &file, &worker.folder, progress)
                .await
            {
                Ok(archive) => {
                    return worker
                        .unpack(archive.path(), |change| progress.last(change))
                        .await;
                }
                Err(e) if wait == 0 || !matches!(e, Error::Unreachable(..)) => return Err(e),
                Err(_) => progress.done.store(before, Relaxed),
            }
            tokio::time::sleep(self.programs.wait(Duration::from_secs(wait))).await;
        }
        unreachable!("the last try returns")
    }

    fn hub(&self) -> &str {
        let own = self.programs.hub.as_deref();
        own.unwrap_or("https://huggingface.co")
    }

    /// The commit of `revision`, or of `main`, and its files.
    async fn list(
        &self,
        repo: &str,
        revision: Option<&str>,
        wanted: impl Fn(&str) -> bool,
    ) -> Result<(String, Vec<File>), Error> {
        let at = revision.map_or(String::new(), |r| format!("/revision/{r}"));
        let url = format!("{}/api/models/{repo}{at}?blobs=true", self.hub());
        let response = self.client.get(url).timeout(Duration::from_secs(30)).send();
        let response = good(response.await.map_err(lost)?)?;
        let strange = || Error::Answer(format!("The file list of {repo} is not valid."));
        let list: Value = serde_json::from_slice(&short(response).await?).map_err(|_| strange())?;
        let hex = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit());
        let sha = list["sha"]
            .as_str()
            .filter(|s| hex(s) && revision.is_none_or(|r| r == *s))
            .ok_or_else(strange)?;
        let mut files = vec![];
        for file in list["siblings"].as_array().ok_or_else(strange)? {
            let path = file["rfilename"].as_str().ok_or_else(strange)?;
            if !wanted(path) {
                continue;
            }
            let sha256 = file["lfs"]["sha256"].as_str().map(str::to_owned);
            let blob = sha256.as_deref().or(file["blobId"].as_str());
            let blob = blob.filter(|b| hex(b)).ok_or_else(strange)?.to_owned();
            // A name from the network never leaves its folder.
            let inside = Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
            let plain = !path.contains(['?', '#', '\\']) && !path.contains(char::is_control);
            files.push(File {
                path: (inside && plain)
                    .then_some(path)
                    .ok_or_else(strange)?
                    .into(),
                size: file["size"].as_u64().ok_or_else(strange)?,
                blob,
                sha256,
            });
        }
        match files.is_empty() {
            true => Err(strange()),
            false => Ok((sha.into(), files)),
        }
    }

    fn room(&self, folder: &Path, size: u64, progress: &Progress) -> Result<(), Error> {
        std::fs::create_dir_all(folder).map_err(disk)?;
        progress.total.store(size, Relaxed);
        let free = rustix::fs::statvfs(folder).map(|s| s.f_bavail * s.f_frsize);
        match free {
            Ok(free) if free < size + SPARE => Err(Error::Setup(format!(
                "There is not enough room on the disk. Free about {:.1} GB and try again.",
                (size + SPARE) as f64 / 1e9
            ))),
            _ => Ok(()),
        }
    }

    /// The layout of the Hugging Face cache, as its own tools write it.
    async fn snapshot(
        &self,
        hub: &Path,
        Repo {
            id: repo, revision, ..
        }: &Repo,
        sha: &str,
        files: &[File],
        progress: &Progress,
    ) -> Result<(), Error> {
        let root = hub.join(format!("models--{}", repo.replace('/', "--")));
        let (blobs, version) = (root.join("blobs"), root.join("snapshots").join(sha));
        for folder in [&blobs, &version, &root.join("refs")] {
            std::fs::create_dir_all(folder).map_err(disk)?;
        }
        // First the list: until all files are there, nobody takes the model as complete.
        let list = files
            .iter()
            .map(|f| json!({ "path": f.path, "size": f.size }));
        let list = json!({ "files": list.collect::<Vec<_>>() }).to_string();
        progress.last(|| {
            std::fs::write(root.join(MANIFEST), list).map_err(disk)?;
            match revision {
                // An old commit is not `main`.
                Some(_) => Ok(()),
                None => std::fs::write(root.join("refs/main"), sha).map_err(disk),
            }
        })?;
        for file in files {
            let blob = blobs.join(&file.blob);
            let size = std::fs::metadata(&blob).map(|m| m.len());
            if size.is_ok_and(|s| s == file.size) {
                progress.done.fetch_add(file.size, Relaxed);
            } else {
                self.fetch(repo, sha, file, &blobs, &blob, progress).await?;
            }
            let link = version.join(&file.path);
            std::fs::create_dir_all(link.parent().expect("in a folder")).map_err(disk)?;
            if std::fs::metadata(&link).is_ok_and(|m| m.len() == file.size) {
                continue;
            }
            let up = "../".repeat(Path::new(&file.path).components().count() + 1);
            // Only a link that leads to nothing, or to an old size.
            progress.last(|| {
                if link.is_symlink() {
                    std::fs::remove_file(&link).map_err(disk)?;
                }
                std::os::unix::fs::symlink(format!("{up}blobs/{}", file.blob), &link).map_err(disk)
            })?;
        }
        Ok(())
    }

    /// Writes next to the place and moves the file there at the end. A lost connection gets three
    /// more tries.
    async fn fetch(
        &self,
        repo: &str,
        sha: &str,
        file: &File,
        parts: &Path,
        to: &Path,
        progress: &Progress,
    ) -> Result<(), Error> {
        old_parts(parts);
        let mut url = Url::parse(self.hub()).expect("an address of this app");
        // It writes each part with percent signs where that is necessary.
        let parts_of = repo
            .split('/')
            .chain(["resolve", sha])
            .chain(file.path.split('/'));
        url.path_segments_mut()
            .expect("a web address")
            .extend(parts_of);
        let before = progress.done.load(Relaxed);
        for wait in [2, 5, 10, 0] {
            match self.stream(url.as_str(), file, parts, progress).await {
                Ok(part) => {
                    std::fs::create_dir_all(to.parent().expect("in a folder")).map_err(disk)?;
                    let done = || part.persist(to).map(|_| ()).map_err(|e| disk(e.error));
                    return progress.last(done);
                }
                Err(e) if wait == 0 || !matches!(e, Error::Unreachable(..)) => return Err(e),
                Err(_) => {}
            }
            progress.done.store(before, Relaxed);
            tokio::time::sleep(self.programs.wait(Duration::from_secs(wait))).await;
        }
        unreachable!("the last try returns")
    }

    async fn stream(
        &self,
        url: &str,
        file: &File,
        parts: &Path,
        progress: &Progress,
    ) -> Result<NamedTempFile, Error> {
        let mut response = good(self.client.get(url).send().await.map_err(lost)?)?;
        let part = tempfile::Builder::new().prefix(PART).tempfile_in(parts);
        let mut part = part.map_err(disk)?;
        let (mut hash, mut size) = (Sha256::new(), 0);
        while let Some(bytes) = response.chunk().await.map_err(lost)? {
            hash.update(&bytes);
            part.write_all(&bytes).map_err(disk)?;
            size += bytes.len() as u64;
            if size > file.size {
                break; // the check after this refuses it
            }
            progress.done.fetch_add(bytes.len() as u64, Relaxed);
        }
        let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if size != file.size || file.sha256.as_ref().is_some_and(|s| *s != hash) {
            let text = format!("{} arrived with an error. Try again.", file.path);
            return Err(Error::Answer(text));
        }
        // A temporary file is only for its owner. The other tools read these files too.
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
        part.as_file().set_permissions(mode).map_err(disk)?;
        Ok(part)
    }

    /// Two archives. The worker compiles the model for this Mac.
    async fn whispernotes(
        &self,
        model: &CoreMlModel,
        folder: &Path,
        progress: &Progress,
    ) -> Result<(), Error> {
        let program = self.programs.coreml.as_ref();
        let program =
            program.ok_or_else(|| Error::Setup("This build has no Core ML worker.".into()))?;
        let weights = "cohere-transcribe-2-nano-coreml.zip";
        let runtime = "nano-runtime.zip";
        let wanted = |p: &str| p == weights || p == runtime;
        let (sha, files) = self.list(&model.hf_id, None, wanted).await?;
        let parent = folder.parent().expect("a folder in a folder");
        let size: u64 = files.iter().map(|f| f.size).sum();
        self.room(parent, size * 3, progress)?;
        progress.total.store(size, Relaxed);
        let part = part_folder(parent)?;
        let at = |name: &str| part.path().join(name);
        for file in &files {
            // This list and this app must want the same content.
            let pinned = file.path != weights || file.sha256 == model.weights_sha256;
            if !pinned {
                return Err(Error::Answer(
                    "The model has changed. Update Openstyle.".into(),
                ));
            }
            self.fetch(
                &model.hf_id,
                &sha,
                file,
                part.path(),
                &at(&file.path),
                progress,
            )
            .await?;
            let into = at("in");
            command(
                "/usr/bin/unzip",
                [
                    "-q".as_ref(),
                    at(&file.path).as_os_str(),
                    "-d".as_ref(),
                    into.as_os_str(),
                ],
            )
            .await?;
        }
        let source = at("in/cohere-transcribe-2-nano-coreml/model");
        let graph = at("in/nano-runtime/graphs/M5");
        let data = source.join("Frontier.mlpackage/Data/com.apple.CoreML");
        std::fs::create_dir_all(data.join("weights")).map_err(disk)?;
        let step = "NanoDecoderStep.mlpackage/Data/com.apple.CoreML/weights/weight.bin";
        for (from, to) in [
            (
                graph.join("Manifest.json"),
                source.join("Frontier.mlpackage/Manifest.json"),
            ),
            (graph.join("model.mlmodel"), data.join("model.mlmodel")),
            (source.join(step), data.join("weights/weight.bin")),
            (graph.join("design.json"), source.join("design.json")),
        ] {
            std::fs::copy(from, to).map_err(disk)?;
        }
        std::fs::write(source.join("profile.txt"), "M5\n").map_err(disk)?;
        let done = part_folder(parent)?;
        command(
            program,
            [
                "--compile-whispernotes".as_ref(),
                source.as_os_str(),
                done.path().as_os_str(),
            ],
        )
        .await?;
        progress.last(|| finish(model, done, folder))
    }
}

/// The last step: the folder gets its mark and its name.
fn finish(model: &CoreMlModel, part: tempfile::TempDir, to: &Path) -> Result<(), Error> {
    let mark = json!({ "id": model.id, "backend": model.backend }).to_string();
    std::fs::write(part.path().join(".ready.json"), mark).map_err(disk)?;
    if !speech::coreml_there(model, part.path()) {
        return Err(Error::Answer("The model has not all its files.".into()));
    }
    if !to.exists() {
        // It fails when another program made the folder just now and put a file there.
        std::fs::rename(part.path(), to).map_err(disk)?;
        let _ = part.keep(); // the temporary name is gone
        return Ok(());
    }
    // Something of before, not complete. All that is there stays; the missing files come in.
    let mut files = vec![];
    walk(part.path(), &mut files).map_err(disk)?;
    let place = |file: &Path| to.join(file.strip_prefix(part.path()).expect("in the folder"));
    let size = |file: &Path| std::fs::metadata(file).map(|m| m.len()).ok();
    let is_mark = |file: &Path| file == part.path().join(".ready.json");
    for file in files.iter().filter(|f| !is_mark(f)) {
        let there = place(file);
        if there.symlink_metadata().is_ok() && size(&there) != size(file) {
            return Err(Error::Setup(format!(
                "The model folder has another version of {}. Move the folder {} away and try again.",
                there.file_name().unwrap_or_default().display(),
                to.display()
            )));
        }
    }
    // The mark comes last: before it, nobody takes the folder as complete.
    files.sort_by_key(|f| is_mark(f));
    for file in &files {
        let there = place(file);
        std::fs::create_dir_all(there.parent().expect("in a folder")).map_err(disk)?;
        // Unlike a move, a link never replaces a file.
        match std::fs::hard_link(file, &there) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(disk(e)),
            _ => {}
        }
    }
    Ok(())
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        match entry.file_type()?.is_dir() {
            true => walk(&entry.path(), files)?,
            false => files.push(entry.path()),
        }
    }
    Ok(())
}

/// A download can go here: TLS, and no address of this Mac or of a private network.
fn public(url: &Url) -> bool {
    let v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        !(ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_multicast()
            || ip.is_documentation()
            || a == 0
            || a >= 240
            || (a == 100 && (64..128).contains(&b))
            || (a == 198 && (18..20).contains(&b)))
    };
    url.scheme() == "https"
        && match url.host() {
            Some(Host::Ipv4(ip)) => v4(ip),
            // Only the public range, without the ones that hold an IPv4 address.
            Some(Host::Ipv6(ip)) => match ip.segments() {
                [0x2001, 0 | 0xdb8, ..] | [0x2002, ..] => false,
                [first, ..] => first & 0xe000 == 0x2000,
            },
            Some(Host::Domain(name)) => {
                let name = name.trim_end_matches('.').to_lowercase();
                let last = name.rsplit('.').next().unwrap_or_default();
                name.contains('.') && !matches!(last, "localhost" | "local" | "internal")
            }
            None => false,
        }
}

pub(crate) fn part_folder(parent: &Path) -> Result<tempfile::TempDir, Error> {
    old_parts(parent);
    let part = tempfile::Builder::new().prefix(PART).tempdir_in(parent);
    part.map_err(disk)
}

/// What a crash of this app left there. Only names of this app, and only old ones: another copy of
/// the app can write now.
fn old_parts(folder: &Path) {
    let day = Duration::from_secs(24 * 3600);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let own = entry.file_name().to_string_lossy().starts_with(PART);
        let changed = entry.metadata().and_then(|m| m.modified());
        let old = changed.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|a| a > day));
        if own && old {
            let path = entry.path();
            let _ = match path.is_dir() {
                true => std::fs::remove_dir_all(path),
                false => std::fs::remove_file(path),
            };
        }
    }
}

pub(crate) async fn command<const N: usize>(
    program: impl AsRef<std::ffi::OsStr>,
    args: [&std::ffi::OsStr; N],
) -> Result<(), Error> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(std::process::Stdio::null());
    let out = command.kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(300), out).await;
    let out = out.map_err(|_| Error::Worker("it takes too long".into()))?;
    let out = out.map_err(|e| Error::Worker(e.to_string()))?;
    match out.status.success() {
        true => Ok(()),
        false => {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(Error::Worker(js::first(js::trim(&text), 300).into()))
        }
    }
}

/// The most bytes of a file list.
const LIST: usize = 8 << 20;

async fn short(mut response: Response) -> Result<Vec<u8>, Error> {
    let mut all = vec![];
    while let Some(part) = response.chunk().await.map_err(lost)? {
        all.extend_from_slice(&part);
        if all.len() > LIST {
            let text = "The file list of Hugging Face is too long.";
            return Err(Error::Answer(text.into()));
        }
    }
    Ok(all)
}

/// What the person reads under the model.
fn told(error: &Error) -> String {
    match error {
        Error::Refused(_, 404, _) => error.words(),
        Error::Refused(who, status, text) => {
            format!("{who} refused the download (HTTP {status}). {text}")
        }
        _ => error.to_string(),
    }
}

fn good(response: Response) -> Result<Response, Error> {
    let status = response.status();
    if !status.is_success() {
        return Err(Error::Refused(
            "Hugging Face".into(),
            status.as_u16(),
            "Try again in a few minutes.".into(),
        ));
    }
    // A company network can answer with its own page.
    let kind = response.headers().get(CONTENT_TYPE);
    if kind.is_some_and(|k| k.as_bytes().starts_with(b"text/html")) {
        let text = "Your network sent a web page and not the model. Open huggingface.co in your browser, accept the notice, and try again.";
        return Err(Error::Answer(text.into()));
    }
    Ok(response)
}

fn lost(error: reqwest::Error) -> Error {
    if error.is_redirect() {
        let text = "Hugging Face sent the download to an address that this app does not trust.";
        return Error::Answer(text.into());
    }
    Error::Unreachable("Hugging Face".into(), error.without_url().to_string())
}

pub(crate) fn disk(error: std::io::Error) -> Error {
    match error.kind() {
        std::io::ErrorKind::StorageFull => {
            Error::Setup("There is no more room on the disk.".into())
        }
        _ => Error::Setup(format!("The model folder cannot be written: {error}")),
    }
}

/// `*` is any text, as in the Hugging Face tools.
fn fits(glob: &str, path: &str) -> bool {
    match glob.split_once('*') {
        None => glob == path,
        Some((start, end)) => {
            path.len() >= start.len() + end.len() && path.starts_with(start) && path.ends_with(end)
        }
    }
}

/// The repository is in the cache with all its files, at this commit when one is given. Without the list of a download, each link must
/// lead to a file and one must hold weights.
pub fn complete(repo: &Path, revision: Option<&str>) -> bool {
    let list = std::fs::read(repo.join(MANIFEST)).ok();
    let list = list.and_then(|l| serde_json::from_slice::<Value>(&l).ok());
    let list = list.as_ref().and_then(|l| l["files"].as_array());
    let partial = std::fs::read_dir(repo.join("blobs")).into_iter().flatten();
    let partial = partial
        .flatten()
        .any(|b| b.file_name().to_string_lossy().ends_with(".incomplete"));
    let versions = std::fs::read_dir(repo.join("snapshots"))
        .into_iter()
        .flatten();
    let wanted = |v: &std::fs::DirEntry| revision.is_none_or(|r| v.file_name() == r);
    let versions = versions.flatten().filter(wanted).map(|v| v.path());
    let mut versions = versions.filter(|v| v.is_dir());
    !partial
        && versions.any(|version| match list {
            Some(list) => list.iter().all(|f| {
                let path = version.join(f["path"].as_str().unwrap_or_default());
                std::fs::metadata(path).is_ok_and(|m| Some(m.len()) == f["size"].as_u64())
            }),
            None => {
                let mut weights = false;
                all_there(&version, &mut weights) && weights
            }
        })
}

fn all_there(folder: &Path, weights: &mut bool) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().all(|entry| {
        let path = entry.path();
        let end = path.extension().and_then(|e| e.to_str());
        *weights |= matches!(end, Some("safetensors" | "npz"));
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => all_there(&path, weights),
            found => found.is_ok(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "parakeet-tdt-0.6b-v3-coreml";

    fn model() -> &'static CoreMlModel {
        DATA.coreml_models.iter().find(|m| m.id == ID).unwrap()
    }

    /// A finished download in its temporary folder.
    fn part(parent: &Path) -> tempfile::TempDir {
        let part = part_folder(parent).unwrap();
        std::fs::create_dir(part.path().join("Encoder.mlmodelc")).unwrap();
        part
    }

    /// A cancel during the last step waits for it. A cancel before it leaves all as it was.
    #[test]
    fn a_cancel_and_the_last_step() {
        let parent = tempfile::tempdir().unwrap();
        let to = parent.path().join(ID);
        std::fs::create_dir(&to).unwrap();
        std::fs::write(to.join("mine.txt"), "mine").unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let entry = |progress: &Arc<Progress>| {
            let work = runtime.spawn(std::future::pending::<()>());
            Entry::Runs(progress.clone(), work.abort_handle())
        };

        let early = Arc::new(Progress::new());
        entry(&early).end();
        let own = part(parent.path());
        assert!(early.last(|| finish(model(), own, &to)).is_err());
        let names = |folder: &Path| std::fs::read_dir(folder).unwrap().count();
        assert_eq!(names(&to), 1, "nothing came and nothing went");
        assert_eq!(names(parent.path()), 1, "the temporary folder is gone");
    }

    #[test]
    fn a_cancel_waits_for_the_last_step() {
        let progress = Arc::new(Progress::new());
        let (started, wait) = std::sync::mpsc::channel();
        let over = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let step = || {
                    started.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(200));
                    over.store(true, Relaxed);
                    Ok(())
                };
                progress.last(step).unwrap();
            });
            wait.recv().unwrap();
            *progress.cancelled() = true;
            assert!(over.load(Relaxed), "the step is complete, and not cut");
        });
        assert!(progress.last(|| Ok(())).is_err(), "and no other step comes");
    }

    #[test]
    fn where_a_download_can_come_from() {
        for (address, good) in [
            ("https://cdn-lfs.huggingface.co/a", true),
            ("https://cas-bridge.xethub.hf.co/a?X-Amz-Signature=b", true),
            ("https://1.1.1.1/a", true),
            ("https://[2606:4700::1111]/a", true),
            ("http://cdn-lfs.huggingface.co/a", false),
            ("file:///etc/passwd", false),
            ("https://localhost/a", false),
            ("https://x.localhost./a", false),
            ("https://nas.local/a", false),
            ("https://router/a", false),
            ("https://127.0.0.1/a", false),
            ("https://2130706433/a", false),
            ("https://10.1.2.3/a", false),
            ("https://172.16.0.1/a", false),
            ("https://192.168.1.1/a", false),
            ("https://169.254.169.254/a", false),
            ("https://100.64.0.1/a", false),
            ("https://0.0.0.0/a", false),
            ("https://[::1]/a", false),
            ("https://[::ffff:10.0.0.1]/a", false),
            ("https://[fd00::1]/a", false),
            ("https://[fe80::1]/a", false),
        ] {
            assert_eq!(public(&Url::parse(address).unwrap()), good, "{address}");
        }
    }

    /// `HF_HUB_OFFLINE`: nothing goes to the network, and a model that is there is no fault.
    #[test]
    fn no_download_without_the_network() {
        let home = tempfile::tempdir().unwrap();
        let there = home
            .path()
            .join("hub/models--mlx-community--Qwen3-ASR-0.6B-8bit/snapshots/a");
        std::fs::create_dir_all(&there).unwrap();
        std::fs::write(there.join("model.safetensors"), "x").unwrap();
        let folder = |name: &str| Some(home.path().join(name));
        let models = Arc::new(Models::new(Programs {
            models: Some(home.path().into()),
            whisper_models: folder("whisper"),
            coreml_models: folder("coreml"),
            offline: true,
            ..Programs::default()
        }));
        for (provider, id) in [
            ("local-mlx", &*DATA.aligner.id),
            ("local-mlx", "qwen3-1.7b-8bit"),
            ("local-mlx-llm", &*DATA.llm_models[0].id),
            ("local-whisper", &*DATA.whisper_models[0].id),
            ("local-coreml", ID),
        ] {
            // Outside of a runtime, a task for a download would panic.
            let refused = models.download(provider, id);
            assert!(
                matches!(refused, Err(Error::Setup(text)) if text.contains("HF_HUB_OFFLINE")),
                "{id}"
            );
            assert_eq!(models.state(provider, id), Some(State::Missing), "{id}");
        }
        assert!(models.download("local-mlx", "qwen3-0.6b-8bit").is_ok());
    }
}
