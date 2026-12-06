use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::{self, FileTimes, OpenOptions};
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow};
use bytes::Bytes;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::{BoxFuture, Shared};
use gpui::http_client::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    LAST_MODIFIED, RANGE,
};
use gpui::http_client::http::request::Parts;
use gpui::http_client::http::{HeaderValue, Method};
use gpui::http_client::{AsyncBody, HttpClient, Inner, Request, Response, Url};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

const USER_AGENT: &str = "sonora";
const CACHE_BYTES: u64 = 128 * 1024 * 1024;
const CACHE_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const CACHE_SWEEP: Duration = Duration::from_secs(60 * 60);
/// How stale a cached image's modified time may grow before a read moves it forward. The
/// eviction order needs no finer grain than this, and refreshing it on every read would write
/// to the disk for every cover drawn.
const CACHE_TOUCH: Duration = Duration::from_secs(60 * 60);

/// How long a connection may take to come up. A cover asked for over a link that is not answering
/// otherwise holds its place in the artwork cache for good, and every tile queued behind it stays
/// blank until the client gives up on it.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a transfer may stall between two reads. This cuts off a read that has stopped rather
/// than a transfer that is slow: a cover of a few megabytes over a thin line takes as long as it
/// takes and is worth waiting for, while a connection that has already died costs frames.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The line a stored image carries ahead of its bytes, so an entry this cache wrote before it
/// kept any of that can still be read as the image it is.
const CACHE_MAGIC: &[u8] = b"sonora-cache/1\n";
/// How long the bytes of an entry the server asked to be revalidated are served without asking
/// it again. A window of none would put a request in front of every cover on the screen however
/// fast the link, and covers a page is scrolled through twice are what this saves.
const RECHECK_AFTER: Duration = Duration::from_secs(60);
/// How long that check may take before the stored bytes are drawn instead. It is short because
/// there is something to fall back on: a cover the server cannot be reached for is worth more
/// than a blank tile.
const RECHECK_TIMEOUT: Duration = Duration::from_secs(4);
/// How many covers one run remembers having checked with the server. The map only saves the
/// requests a second look at a cover would make, so it is emptied whole rather than trimmed.
const CHECKED_ITEMS: usize = 4096;

type Sent = Pin<Box<dyn Future<Output = Result<Response<AsyncBody>>> + Send>>;
/// A cacheable GET on its way, which every caller asking for the same url meanwhile awaits
/// instead of sending its own.
type Flight = Shared<BoxFuture<'static, Result<(StatusCode, Bytes), Arc<anyhow::Error>>>>;
type Flights = Arc<Mutex<HashMap<String, Flight>>>;

pub struct Client {
    inner: reqwest::Client,
    handle: Handle,
    user_agent: HeaderValue,
    cache: Option<Arc<DiskCache>>,
    flights: Flights,
}

impl Client {
    pub fn new(handle: Handle) -> Self {
        let root = dirs::cache_dir().map(|root| root.join("sonora").join("images"));
        Self::with_cache(handle, root)
    }

    /// A client that keeps images under `root`, or none when there is no root or it cannot be
    /// made. The first sweep runs in the background, so a launch never waits on the folder.
    fn with_cache(handle: Handle, root: Option<PathBuf>) -> Self {
        let _guard = handle.enter();
        let cache = root.and_then(|root| match DiskCache::new(root, CACHE_BYTES, CACHE_AGE) {
            Ok(cache) => Some(Arc::new(cache)),
            Err(error) => {
                log::warn!("artwork: cannot initialize the disk cache: {error}");
                None
            }
        });
        if let Some(cache) = cache.clone() {
            handle.spawn_blocking(move || cache.sweep());
        }
        Self {
            inner: music::tls::preconfigure(reqwest::Client::builder())
                .user_agent(USER_AGENT)
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_TIMEOUT)
                .build()
                .unwrap_or_default(),
            handle: handle.clone(),
            user_agent: HeaderValue::from_static(USER_AGENT),
            cache,
            flights: Flights::default(),
        }
    }
}

impl HttpClient for Client {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> Sent {
        let client = self.inner.clone();
        let handle = self.handle.clone();
        let cache = self.cache.clone();
        let flights = self.flights.clone();

        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let body = read(body)?;

            let (status, bytes) = match shareable(&parts, body.as_deref()) {
                true => {
                    let key = flight_key(&parts);
                    let (flight, start) = {
                        let mut waiting = lock(&flights);
                        match waiting.get(&key) {
                            Some(flight) => (flight.clone(), None),
                            None => {
                                let (sender, receiver) = oneshot::channel();
                                let flight = async move {
                                    receiver.await.map_err(|error| {
                                        Arc::new(anyhow!("cacheable request stopped: {error}"))
                                    })?
                                }
                                .boxed()
                                .shared();
                                waiting.insert(key.clone(), flight.clone());
                                (flight, Some((sender, key)))
                            }
                        }
                    };
                    if let Some((sender, key)) = start {
                        // A stopped runtime can drop the task inline, and Landing locks flights.
                        let landing = Landing { flights, key };
                        handle.spawn(async move {
                            let fetched = cached(client, parts, body, cache, landing).await;
                            sender.send(fetched.map_err(Arc::new)).ok();
                        });
                    }
                    flight.await.map_err(|error| anyhow!("{error:#}"))?
                }
                false => {
                    let fetched = handle.spawn(async move {
                        fetch(&client, parts, body, None)
                            .await
                            .map(|(status, bytes, _)| (status, bytes))
                    });
                    fetched.await??
                }
            };
            Ok(Response::builder()
                .status(status)
                .body(AsyncBody::from(bytes))?)
        })
    }
}

/// Takes a finished GET out of the flights once its image is on disk, or as soon as it fails or
/// is dropped, so the next request for the url reads the disk cache or tries again. Until then an
/// identical request shares the bytes this one already holds.
struct Landing {
    flights: Flights,
    key: String,
}

impl Drop for Landing {
    fn drop(&mut self) {
        lock(&self.flights).remove(&self.key);
    }
}

/// What a stored image has to say about itself the next time it is asked for.
#[derive(Clone)]
struct Stored {
    /// The validators the server gave the bytes with, so they can be asked about again rather
    /// than downloaded a second time.
    etag: Option<String>,
    modified: Option<String>,
    /// When the bytes arrived, which is what the freshness window is measured from.
    fetched: SystemTime,
    /// The server asked to be told about every reuse of them.
    revalidate: bool,
}

/// What the cache has for a url: the bytes, what is known about them, and whether the server asked
/// to be told about them again before they are used.
struct Held {
    bytes: Vec<u8>,
    stored: Stored,
    due: bool,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            etag: None,
            modified: None,
            fetched: SystemTime::now(),
            revalidate: false,
        }
    }
}

/// The bytes of an entry as they are written: the magic, what is known about them, a blank line
/// and the image itself.
fn encode(bytes: &[u8], stored: &Stored) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 128);
    out.extend_from_slice(CACHE_MAGIC);
    let mut line = |name: &str, value: &str| {
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value.as_bytes());
        out.push(b'\n');
    };
    if let Some(etag) = &stored.etag {
        line("etag", etag);
    }
    if let Some(modified) = &stored.modified {
        line("modified", modified);
    }
    let fetched = stored
        .fetched
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string();
    line("fetched", &fetched);
    line(
        "revalidate",
        match stored.revalidate {
            true => "1",
            false => "0",
        },
    );
    out.push(b'\n');
    out.extend_from_slice(bytes);
    out
}

/// The image in an entry and what is known about it. A file that does not start with the magic is
/// an image this cache wrote before it kept any of that, and is read as one with nothing known:
/// it is never checked with the server, and it ages out the way it always did.
fn decode(raw: &[u8]) -> (Vec<u8>, Stored) {
    let mut stored = Stored::default();
    let Some(rest) = raw.strip_prefix(CACHE_MAGIC) else {
        return (raw.to_vec(), stored);
    };
    let at = rest
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .unwrap_or(rest.len());
    let (header, body) = match rest.len() >= at + 2 {
        true => (&rest[..at], &rest[at + 2..]),
        false => (&rest[..at], &[][..]),
    };
    for line in String::from_utf8_lossy(header).lines() {
        let Some((name, value)) = line.split_once(": ") else {
            continue;
        };
        match name {
            "etag" => stored.etag = Some(value.to_owned()),
            "modified" => stored.modified = Some(value.to_owned()),
            "fetched" => {
                stored.fetched = value
                    .parse::<u64>()
                    .map(|seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
                    .unwrap_or_else(|_| SystemTime::now());
            }
            "revalidate" => stored.revalidate = value == "1",
            _ => {}
        }
    }
    (body.to_vec(), stored)
}

/// Answers a cacheable GET from the disk cache, or from the network, storing an image that may
/// be kept. `landing` goes with the store, so the url stays in flight until the file is written.
async fn cached(
    client: reqwest::Client,
    parts: Parts,
    body: Option<Vec<u8>>,
    cache: Option<Arc<DiskCache>>,
    landing: Landing,
) -> Result<(StatusCode, Bytes)> {
    let uri = parts.uri.to_string();
    let held = if let Some(cache) = cache.clone() {
        let read = uri.clone();
        tokio::task::spawn_blocking(move || cache.fresh(&read))
            .await
            .unwrap_or_else(|error| {
                log::warn!("artwork: cannot read the disk cache: {error}");
                None
            })
    } else {
        None
    };
    let held = match held {
        Some(held) if !held.due => return Ok((StatusCode::OK, held.bytes.into())),
        held => held,
    };

    let fetched = fetch(&client, parts, body, held.as_ref().map(|held| &held.stored)).await;
    let (status, bytes, stored) = match fetched {
        Ok(answer) => answer,
        Err(error) => {
            let Some(held) = held else {
                return Err(error);
            };
            log::debug!("artwork: cannot recheck the cached cover: {error}");
            return Ok((StatusCode::OK, held.bytes.into()));
        }
    };
    if let Some(held) = held {
        if status == StatusCode::NOT_MODIFIED {
            if let Some(cache) = &cache {
                cache.checked(&uri);
            }
            return Ok((StatusCode::OK, held.bytes.into()));
        }
        if !status.is_success() {
            log::debug!("artwork: keeping the cached cover after HTTP {status}");
            return Ok((StatusCode::OK, held.bytes.into()));
        }
    }

    if status == StatusCode::OK
        && let Some(stored) = stored
        && let Some(cache) = cache
    {
        let written = bytes.clone();
        drop(tokio::task::spawn_blocking(move || {
            cache.put(&uri, &written, &stored);
            drop(landing);
        }));
    }
    Ok((status, bytes))
}

/// Sends a request and reads the whole answer, with metadata for an image the disk cache may
/// keep: one the server did not mark private or not to be stored. A GET or HEAD that loses its
/// connection is sent once more, since a pooled connection the server already closed fails the
/// first request put on it, and a cover that failed stays a placeholder while it is on screen.
async fn fetch(
    client: &reqwest::Client,
    parts: Parts,
    body: Option<Vec<u8>>,
    held: Option<&Stored>,
) -> Result<(StatusCode, Bytes, Option<Stored>)> {
    let again = matches!(parts.method, Method::GET | Method::HEAD).then(|| body.clone());
    match (exchange(client, &parts, body, held).await, again) {
        (Err(error), Some(body)) if dropped(&error) => {
            log::debug!("http: sending again after a dropped connection: {error}");
            Ok(exchange(client, &parts, body, held).await?)
        }
        (answer, _) => Ok(answer?),
    }
}

/// Whether a request failed because its connection went away rather than because the server
/// answered or the request ran out of time, so sending it again may succeed. Reqwest reports a
/// body cut off after the headers as a decode error.
fn dropped(error: &reqwest::Error) -> bool {
    (error.is_request() || error.is_body() || error.is_decode()) && !error.is_timeout()
}

/// One round trip of [`fetch`].
async fn exchange(
    client: &reqwest::Client,
    parts: &Parts,
    body: Option<Vec<u8>>,
    held: Option<&Stored>,
) -> reqwest::Result<(StatusCode, Bytes, Option<Stored>)> {
    let cacheable = shareable(parts, body.as_deref());
    let mut outgoing = client
        .request(parts.method.clone(), parts.uri.to_string())
        .headers(parts.headers.clone());
    if let Some(held) = held {
        if let Some(etag) = &held.etag {
            outgoing = outgoing.header(IF_NONE_MATCH, etag.as_str());
        }
        if let Some(modified) = &held.modified {
            outgoing = outgoing.header(IF_MODIFIED_SINCE, modified.as_str());
        }
        outgoing = outgoing.timeout(RECHECK_TIMEOUT);
    }
    if let Some(body) = body {
        outgoing = outgoing.body(body);
    }

    let incoming = outgoing.send().await.map_err(reqwest::Error::without_url)?;
    let status = incoming.status();
    let is_image = incoming
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("image/"));
    if cacheable && is_image && music::cover::is_stand_in(&incoming) {
        log::debug!("artwork: the server returned a temporary cover");
        return Ok((StatusCode::NOT_FOUND, Bytes::new(), None));
    }
    let private = incoming
        .headers()
        .get(CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').map(str::trim).any(|value| {
                value.eq_ignore_ascii_case("no-store") || value.eq_ignore_ascii_case("private")
            })
        });
    let stored = (is_image && !private).then(|| Stored {
        etag: header(&incoming, ETAG),
        modified: header(&incoming, LAST_MODIFIED),
        fetched: SystemTime::now(),
        revalidate: asks_to_recheck(incoming.headers()),
    });
    let bytes = incoming
        .bytes()
        .await
        .map_err(reqwest::Error::without_url)?;
    Ok((status, bytes, stored))
}

/// Images kept on disk between launches, one file per url named by its hash. Reads and writes
/// go to the files directly, and the lock only guards the running total, so a cover already
/// cached never waits on another read, a write or a sweep of the whole folder.
struct DiskCache {
    root: PathBuf,
    max_bytes: u64,
    /// What a sweep over `max_bytes` evicts down to, so the next one waits for a quarter of the
    /// cache to fill again rather than coming with the very next write.
    low_bytes: u64,
    max_age: Duration,
    ledger: Mutex<Ledger>,
    /// Held by the sweep under way. A write that finds it taken leaves the sweep to that one.
    sweeping: Mutex<()>,
}

/// Tracks the last sweep and the estimated bytes on disk once the first sweep has counted them.
/// Only a sweep can lower the estimate, so concurrent writes or removals can leave it too high.
struct Ledger {
    bytes: Option<u64>,
    swept: Instant,
    /// What writes have added since the sweep under way began counting the folder, which its
    /// count may have missed. `None` while no sweep is counting.
    landed: Option<u64>,
    /// Covers revalidated without a replacement body, remembered without rewriting their files.
    checked: HashMap<String, SystemTime>,
}

impl DiskCache {
    fn new(root: PathBuf, max_bytes: u64, max_age: Duration) -> std::io::Result<Self> {
        fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            max_bytes,
            low_bytes: max_bytes - max_bytes / 4,
            max_age,
            ledger: Mutex::new(Ledger {
                bytes: None,
                swept: Instant::now(),
                landed: None,
                checked: HashMap::new(),
            }),
            sweeping: Mutex::new(()),
        })
    }

    /// Reads an entry without holding the ledger lock through disk IO, and marks validators
    /// due when the server asked for revalidation and the reuse window has passed.
    fn fresh(&self, url: &str) -> Option<Held> {
        let path = self.path(url);
        let metadata = fs::metadata(&path).ok()?;
        let age = metadata
            .modified()
            .unwrap_or(SystemTime::UNIX_EPOCH)
            .elapsed()
            .ok();
        if age.is_some_and(|age| age > self.max_age) {
            fs::remove_file(&path).ok();
            return None;
        }

        match fs::read(&path) {
            Ok(raw) => {
                if age.is_none_or(|age| age > CACHE_TOUCH) {
                    touch(&path);
                }
                let (bytes, stored) = decode(&raw);
                let due = self.due(url, &stored);
                Some(Held { bytes, stored, due })
            }
            Err(_) => {
                fs::remove_file(&path).ok();
                None
            }
        }
    }

    /// Whether the server's freshness window has elapsed since arrival or the latest 304.
    fn due(&self, url: &str, stored: &Stored) -> bool {
        if !stored.revalidate {
            return false;
        }
        let since = lock(&self.ledger)
            .checked
            .get(url)
            .copied()
            .unwrap_or(stored.fetched)
            .max(stored.fetched);
        since.elapsed().is_ok_and(|age| age >= RECHECK_AFTER)
    }

    /// Records a successful conditional request in memory, so a 304 writes nothing to disk.
    fn checked(&self, url: &str) {
        let mut ledger = lock(&self.ledger);
        if ledger.checked.len() >= CHECKED_ITEMS {
            ledger.checked.clear();
        }
        ledger.checked.insert(url.to_owned(), SystemTime::now());
    }

    fn put(&self, url: &str, bytes: &[u8], stored: &Stored) {
        let entry = encode(bytes, stored);
        if entry.len() as u64 > self.max_bytes {
            return;
        }

        let path = self.path(url);
        let written = (|| {
            let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
            file.write_all(&entry)?;
            file.persist(&path)?;
            std::io::Result::Ok(())
        })();
        if let Err(error) = written {
            log::debug!("artwork: cannot write a disk cache entry: {error}");
            return;
        }

        let due = {
            let mut ledger = lock(&self.ledger);
            ledger.bytes = ledger
                .bytes
                .map(|total| total.saturating_add(entry.len() as u64));
            if let Some(landed) = &mut ledger.landed {
                *landed = landed.saturating_add(entry.len() as u64);
            }
            ledger.bytes.is_none_or(|total| total > self.max_bytes)
                || ledger.swept.elapsed() >= CACHE_SWEEP
        };
        if due {
            self.sweep();
        }
    }

    /// Drops expired images and evicts the least recently used images down to `low_bytes` if the
    /// cache exceeds `max_bytes`. One sweep runs at a time and repeats if concurrent writes take
    /// the total back over the limit.
    fn sweep(&self) {
        let sweeping = match self.sweeping.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        loop {
            lock(&self.ledger).landed = Some(0);
            let kept = self.scan();
            let mut ledger = lock(&self.ledger);
            if !self.settle(&mut ledger, kept) {
                // The folder is let go before the total, so a write still waiting to add to the
                // total finds no sweep under way and runs its own.
                drop(sweeping);
                return;
            }
        }
    }

    /// Expires and evicts as [`Self::sweep`] says, and returns the bytes left on disk, or
    /// `None` when the folder cannot be read.
    fn scan(&self) -> Option<u64> {
        let now = SystemTime::now();
        let mut entries = Vec::new();
        for item in fs::read_dir(&self.root).ok()?.flatten() {
            let path = item.path();
            if !cache_entry(&path) {
                continue;
            }
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            let used = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if now.duration_since(used).is_ok_and(|age| age > self.max_age) {
                fs::remove_file(path).ok();
            } else {
                entries.push((path, used, metadata.len()));
            }
        }

        let mut bytes = entries.iter().map(|(_, _, size)| size).sum::<u64>();
        if bytes > self.max_bytes {
            entries.sort_unstable_by_key(|(_, used, _)| *used);
            for (path, _, size) in entries {
                if bytes <= self.low_bytes {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    bytes = bytes.saturating_sub(size);
                }
            }
        }
        Some(bytes)
    }

    /// Ends a sweep's count: the total becomes the bytes it `kept` plus what landed while it
    /// counted, and the answer is whether those writes alone took it over `max_bytes`. A sweep
    /// that could not read the folder leaves the total as it was.
    fn settle(&self, ledger: &mut Ledger, kept: Option<u64>) -> bool {
        let landed = ledger.landed.take().unwrap_or(0);
        let Some(kept) = kept else {
            return false;
        };
        let total = kept.saturating_add(landed);
        ledger.bytes = Some(total);
        ledger.swept = Instant::now();
        kept <= self.max_bytes && total > self.max_bytes
    }

    fn path(&self, url: &str) -> PathBuf {
        self.root.join(key(url))
    }
}

/// Takes `mutex` whether or not a thread panicked holding it, since everything it guards is
/// left whole between statements.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Moves an image's modified time to now, which is when the cache counts it as last used.
fn touch(path: &Path) {
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let now = SystemTime::now();
        file.set_times(FileTimes::new().set_accessed(now).set_modified(now))
            .ok();
    }
}

/// Whether a request may share another's flight and the disk cache: a GET whose answer rests on
/// its url and headers alone. A body, credentials or a range make the answer the caller's own.
fn shareable(parts: &Parts, body: Option<&[u8]>) -> bool {
    parts.method == Method::GET
        && body.is_none_or(<[u8]>::is_empty)
        && !parts.headers.contains_key(AUTHORIZATION)
        && !parts.headers.contains_key(COOKIE)
        && !parts.headers.contains_key(RANGE)
}

/// What two cacheable GETs must have in common to share one flight: the url and every header,
/// so a request that asks for another representation, through `Accept` or anything else, sends
/// its own.
fn flight_key(parts: &Parts) -> String {
    let mut key = parts.uri.to_string();
    for (name, value) in &parts.headers {
        write!(key, "\n{name}: {}", value.as_bytes().escape_ascii()).ok();
    }
    key
}

fn key(url: &str) -> String {
    Sha256::digest(url.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn cache_entry(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// A header of an answer as owned text, for the copy the cache keeps of it.
fn header(answer: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    answer
        .headers()
        .get(&name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

/// Whether an answer asked to be checked with the server before its bytes are used again. The
/// server is the one that knows whether the art behind a cover url has changed, and `no-cache` is
/// how it says so; a `max-age` of nought says the same thing.
fn asks_to_recheck(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').map(str::trim).any(|value| {
                value.eq_ignore_ascii_case("no-cache")
                    || value.eq_ignore_ascii_case("must-revalidate")
                    || value.eq_ignore_ascii_case("max-age=0")
            })
        })
}

fn read(body: AsyncBody) -> Result<Option<Vec<u8>>> {
    match body.0 {
        Inner::Empty => Ok(None),
        Inner::Bytes(mut cursor) => {
            let mut bytes = Vec::new();
            cursor.read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        }
        Inner::AsyncReader(_) => Err(anyhow!("streaming request bodies are not supported")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aged(path: &Path, age: Duration) {
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(SystemTime::now() - age))
            .unwrap();
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// A GET that carries a body has an answer of its own, so it neither shares a flight nor
    /// reads or fills the disk cache, while one without a body does.
    #[test]
    fn a_get_with_a_body_is_not_shared() {
        let get = || {
            Request::get("https://example.com/cover")
                .body(())
                .unwrap()
                .into_parts()
                .0
        };
        assert!(shareable(&get(), None));
        assert!(shareable(&get(), Some(&[][..])));
        assert!(!shareable(&get(), Some(&b"query"[..])));
    }

    #[test]
    fn reads_a_cached_image_and_refreshes_a_stale_age() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(86_400)).unwrap();
        cache.put("https://example.com/cover", b"image", &Stored::default());

        let path = cache.path("https://example.com/cover");
        aged(&path, CACHE_TOUCH * 2);
        let old = modified(&path);

        assert_eq!(
            cache
                .fresh("https://example.com/cover")
                .map(|held| held.bytes),
            Some(b"image".to_vec())
        );
        assert!(modified(&path) > old);
    }

    #[test]
    fn removes_expired_images() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(60)).unwrap();
        cache.put("expired", b"old", &Stored::default());
        let expired = cache.path("expired");
        aged(&expired, Duration::from_secs(120));
        cache.sweep();

        assert!(!expired.exists());
    }

    #[test]
    fn evicts_the_least_recently_used_image_at_the_size_limit() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 256, Duration::from_secs(60)).unwrap();
        let old_image = [b'x'; 130];
        let new_image = [b'y'; 130];
        cache.put("old", &old_image, &Stored::default());
        let old = cache.path("old");
        aged(&old, Duration::from_secs(30));
        cache.put("new", &new_image, &Stored::default());

        assert!(!old.exists());
        assert_eq!(
            cache.fresh("new").map(|held| held.bytes),
            Some(new_image.to_vec())
        );
        assert!(lock(&cache.ledger).bytes.unwrap() <= 256);
    }

    #[test]
    fn keeps_the_validators_a_server_gave_an_image() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(60)).unwrap();
        let stored = Stored {
            etag: Some("\"6814b7f7f2d28017\"".to_owned()),
            modified: Some("Thu, 08 Oct 2026 07:28:14 GMT".to_owned()),
            revalidate: true,
            ..Stored::default()
        };
        cache.put("https://example.com/cover", b"image", &stored);

        let held = cache.fresh("https://example.com/cover").unwrap();

        assert_eq!(held.bytes, b"image".to_vec());
        assert_eq!(held.stored.etag.as_deref(), Some("\"6814b7f7f2d28017\""));
        assert_eq!(
            held.stored.modified.as_deref(),
            Some("Thu, 08 Oct 2026 07:28:14 GMT")
        );
        assert!(held.stored.revalidate);
        // Freshly fetched, so the window has not passed and the server is left alone.
        assert!(!held.due);
    }

    #[test]
    fn reads_an_entry_written_before_the_header() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(60)).unwrap();
        let path = cache.path("https://example.com/cover");
        fs::write(&path, b"image").unwrap();

        let held = cache.fresh("https://example.com/cover").unwrap();

        assert_eq!(held.bytes, b"image".to_vec());
        assert!(held.stored.etag.is_none());
        assert!(!held.stored.revalidate);
        // Nothing is known about it, so it is never checked with the server.
        assert!(!held.due);
    }

    #[test]
    fn a_server_that_asks_for_a_recheck_is_asked_once_the_window_passes() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(60)).unwrap();
        let url = "https://example.com/cover";
        let old = SystemTime::now() - Duration::from_secs(2 * RECHECK_AFTER.as_secs());

        let asked = Stored {
            revalidate: true,
            fetched: old,
            ..Stored::default()
        };
        assert!(cache.due(url, &asked));

        let kept = Stored {
            revalidate: false,
            ..asked
        };
        assert!(!cache.due(url, &kept));
    }

    #[test]
    fn a_cover_checked_this_run_is_not_checked_again() {
        let root = tempfile::tempdir().unwrap();
        let cache =
            DiskCache::new(root.path().to_path_buf(), 4096, Duration::from_secs(60)).unwrap();
        let url = "https://example.com/cover";
        let stored = Stored {
            revalidate: true,
            fetched: SystemTime::now() - Duration::from_secs(2 * RECHECK_AFTER.as_secs()),
            ..Stored::default()
        };
        assert!(cache.due(url, &stored));

        cache.checked(url);

        assert!(!cache.due(url, &stored));
    }
}
