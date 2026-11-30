use crate::engine;
use rune::{Image, ImageCache, ImageLimits, Pixels, Waker};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};
use url::Url;

const MAX_ICON: usize = 128 * 1024;
const CACHE_LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const LIMITS: ImageLimits = ImageLimits::new()
    .with_max_side(1024)
    .with_max_pixels(1024 * 1024)
    .with_max_alloc(8 * 1024 * 1024);

struct Request {
    id: u64,
    origin: String,
    revision: u64,
}
enum Job {
    Load(Request),
    Clear(u64),
}
enum Reply {
    Icon(Request, Option<Image>),
    Cleared(u64, io::Result<()>),
}
struct Entry {
    website: String,
    origin: String,
    image: Option<Image>,
    revision: u64,
}

pub(super) struct ProjectFavicons {
    requests: Sender<Job>,
    replies: Receiver<Reply>,
    icons: HashMap<u64, Entry>,
    revision: u64,
}

impl ProjectFavicons {
    pub fn start(directory: PathBuf, wake: Waker) -> io::Result<Self> {
        let (requests, pending) = mpsc::channel::<Job>();
        let (loaded, replies) = mpsc::channel();
        thread::Builder::new()
            .name("spidey-favicons".into())
            .spawn(move || {
                let decoder = ImageCache::new(Arc::new(|| {}));
                while let Ok(job) = pending.recv() {
                    let request = match job {
                        Job::Load(request) => request,
                        Job::Clear(id) => {
                            let result = fs::remove_file(directory.join(format!("{id}.icon")))
                                .or_else(|error| {
                                    if error.kind() == io::ErrorKind::NotFound {
                                        Ok(())
                                    } else {
                                        Err(error)
                                    }
                                });
                            if loaded.send(Reply::Cleared(id, result)).is_err() {
                                break;
                            }
                            wake();
                            continue;
                        }
                    };
                    let path = directory.join(format!("{}.icon", request.id));
                    let icon = load(&path, &request.origin, &decoder);
                    let ready = icon.is_some();
                    if loaded.send(Reply::Icon(request, icon)).is_err() {
                        break;
                    }
                    if ready {
                        wake();
                    }
                }
            })?;
        Ok(Self {
            requests,
            replies,
            icons: HashMap::new(),
            revision: 0,
        })
    }

    pub fn request(&mut self, id: u64, website: &str) {
        if self
            .icons
            .get(&id)
            .is_some_and(|entry| entry.website == website)
        {
            return;
        }
        let Some(origin) = Url::parse(website)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            })
            .map(|url| url.origin().ascii_serialization())
        else {
            return;
        };
        if let Some(entry) = self.icons.get_mut(&id)
            && entry.origin == origin
        {
            entry.website = website.to_owned();
            return;
        }
        self.revision += 1;
        self.icons.insert(
            id,
            Entry {
                website: website.to_owned(),
                origin: origin.clone(),
                image: None,
                revision: self.revision,
            },
        );
        let _ = self.requests.send(Job::Load(Request {
            id,
            origin,
            revision: self.revision,
        }));
    }

    pub fn clear(&mut self, id: u64) -> bool {
        self.icons.remove(&id);
        self.requests.send(Job::Clear(id)).is_ok()
    }

    pub fn poll(&mut self) -> (bool, Vec<(u64, io::Result<()>)>) {
        let mut changed = false;
        let mut cleared = Vec::new();
        for reply in self.replies.try_iter() {
            match reply {
                Reply::Icon(request, image) => {
                    if let Some(entry) = self.icons.get_mut(&request.id)
                        && entry.revision == request.revision
                        && image.is_some()
                    {
                        entry.image = image;
                        changed = true;
                    }
                }
                Reply::Cleared(id, result) => cleared.push((id, result)),
            }
        }
        (changed, cleared)
    }

    pub fn get(&self, id: u64) -> Option<&Pixels> {
        self.icons.get(&id)?.image.as_ref().map(Image::pixels)
    }
}

fn decode(bytes: &[u8], decoder: &ImageCache) -> Option<Image> {
    if bytes.is_empty() || bytes.len() > MAX_ICON {
        return None;
    }
    let image = decoder.load_scaled_with_limits(Arc::<[u8]>::from(bytes), 20.0, 2.0, LIMITS);
    image.wait().ok()?;
    Some(image)
}

fn load(path: &Path, origin: &str, decoder: &ImageCache) -> Option<Image> {
    let mut bytes = Vec::new();
    let cached = File::open(path).ok().and_then(|file| {
        let fresh = file
            .metadata()
            .and_then(|value| value.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age < CACHE_LIFETIME);
        file.take((origin.len() + MAX_ICON + 2) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let break_at = bytes.iter().position(|byte| *byte == b'\n')?;
        if &bytes[..break_at] != origin.as_bytes() {
            return None;
        }
        let image = decode(&bytes[break_at + 1..], decoder)?;
        Some((image, fresh))
    });
    if let Some((image, true)) = cached.as_ref() {
        return Some(image.clone());
    }
    if let Ok(output) = Command::new(engine::executable())
        .arg("--favicon")
        .arg(origin)
        .output()
        && output.status.success()
        && let Some(image) = decode(&output.stdout, decoder)
    {
        let _ = store(path, origin, &output.stdout);
        return Some(image);
    }
    cached.map(|(image, _)| image)
}

fn store(path: &Path, origin: &str, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    let result = (|| {
        let mut file = File::create(&temporary)?;
        writeln!(file, "{origin}")?;
        file.write_all(bytes)?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
