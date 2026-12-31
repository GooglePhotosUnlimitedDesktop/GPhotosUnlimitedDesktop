use crate::api::{ByteGate, CommitUpload, Download, PhotosApi};
use crate::auth::{Bearer, now_s, renew};
use crate::http::{MAX_RESPONSE, check_status, read_limited};
use crate::parts::Parts;
use crate::{ApiError, Credential, HttpOptions, Result};
use async_trait::async_trait;
use base64::Engine as _;
use bytes::Bytes;
use domain::AccountId;
use futures_util::{StreamExt as _, stream};
use photos_protocol::library::{self, LibraryPage};
use photos_protocol::messages::{self, Commit, DeviceProfile, UploadReceipt};
use photos_protocol::{ProtocolError, endpoints as paths};
use reqwest::{Client, StatusCode, header};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt as _;
use tokio::sync::Mutex;

const CHUNK: usize = 256 * 1024;

/// [`PhotosApi`] over HTTP for one signed-in account.
pub struct GooglePhotos {
    account: AccountId,
    credential: Credential,
    client: Client,
    downloads: Client,
    uploads: Client,
    parts: Parts,
    options: HttpOptions,
    user_agent: String,
    /// Held while renewing, so parallel calls renew once.
    bearer: Mutex<Option<Bearer>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Retry {
    Yes,
    /// The call may have had an effect the answer did not report.
    No,
}

impl GooglePhotos {
    pub fn new(credential: Credential, options: HttpOptions) -> Result<Self> {
        Ok(Self {
            account: AccountId::from_email(credential.email()),
            client: options.client()?,
            downloads: options.download_client()?,
            uploads: options.upload_client()?,
            parts: Parts::default(),
            user_agent: paths::user_agent(credential.language()),
            credential,
            options,
            bearer: Mutex::new(None),
        })
    }

    async fn token(&self) -> Result<String> {
        let mut bearer = self.bearer.lock().await;
        if let Some(current) = bearer.as_ref().filter(|b| b.is_fresh()) {
            return Ok(current.token.clone());
        }
        let renewed = renew(&self.client, &self.options, &self.credential).await?;
        let token = renewed.token.clone();
        *bearer = Some(renewed);
        Ok(token)
    }

    /// Drops a token the server refused, unless it was already replaced.
    async fn forget(&self, token: &str) {
        let mut bearer = self.bearer.lock().await;
        if bearer.as_ref().is_some_and(|b| b.token == token) {
            *bearer = None;
        }
    }

    /// Runs one authenticated call with token renewal, backoff and signals.
    async fn call<T, F>(&self, retry: Retry, mut send: impl FnMut(String) -> F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        let (mut attempt, mut renewed) = (0, false);
        loop {
            let (error, may_retry) = match self.token().await {
                // Nothing was sent yet, so failing to renew is always retryable.
                Err(error) => (error, true),
                Ok(token) => match send(token.clone()).await {
                    Ok(value) => return Ok(value),
                    Err(ApiError::Http(401)) if !renewed => {
                        renewed = true;
                        self.forget(&token).await;
                        continue;
                    }
                    Err(ApiError::Http(401)) => return Err(crate::AuthError::Rejected.into()),
                    // A 429 was refused before doing anything.
                    Err(error) => {
                        let safe = retry == Retry::Yes || matches!(error, ApiError::RateLimited { .. });
                        (error, safe)
                    }
                },
            };
            self.options.signal(&error);
            attempt += 1;
            if !may_retry || !error.is_transient() || attempt >= self.options.retry.attempts {
                return Err(error);
            }
            tokio::time::sleep(self.options.retry.delay(attempt - 1, &error)).await;
        }
    }

    async fn post(&self, path: &str, body: Vec<u8>, retry: Retry) -> Result<Bytes> {
        let url = format!("{}{path}", self.options.endpoints.data);
        let body = Bytes::from(body);
        self.call(retry, |token| {
            let request = self
                .client
                .post(&url)
                .timeout(self.options.request_timeout)
                .bearer_auth(token)
                .header(header::USER_AGENT, &self.user_agent)
                .header(header::ACCEPT_LANGUAGE, self.credential.language())
                .header(header::CONTENT_TYPE, "application/x-protobuf")
                .header("x-goog-ext-173412678-bin", "CgcIAhClARgC")
                .header("x-goog-ext-174067345-bin", "CgIIAg==")
                .body(body.clone());
            async move {
                let response = request.send().await.map_err(|error| ApiError::from_reqwest(&error))?;
                read_limited(check_status(response)?, MAX_RESPONSE).await
            }
        })
        .await
    }

    async fn library(&self, body: Vec<u8>) -> Result<LibraryPage> {
        let raw = self.post(paths::LIBRARY_SYNC, body, Retry::Yes).await?;
        Ok(library::parse_page(&raw)?)
    }

    async fn upload_session(&self, size: u64, sha1: &[u8; 20]) -> Result<String> {
        let url = format!("{}{}", self.options.endpoints.upload, paths::UPLOAD);
        let hash = format!("sha1={}", base64::engine::general_purpose::STANDARD.encode(sha1));
        let body = Bytes::from(messages::upload_token_request(size));
        self.call(Retry::Yes, |token| {
            let request = self
                .client
                .post(&url)
                .timeout(self.options.request_timeout)
                .bearer_auth(token)
                .header(header::USER_AGENT, &self.user_agent)
                .header(header::ACCEPT_LANGUAGE, self.credential.language())
                .header(header::CONTENT_TYPE, "application/x-protobuf")
                .header("X-Goog-Hash", &hash)
                .header("X-Upload-Content-Length", size)
                .body(body.clone());
            async move {
                let response = check_status(request.send().await.map_err(|error| ApiError::from_reqwest(&error))?)?;
                let id = response.headers().get("X-GUploader-UploadID").and_then(|value| value.to_str().ok());
                id.filter(|id| !id.is_empty()).map(str::to_owned).ok_or(ProtocolError::Missing("upload id").into())
            }
        })
        .await
    }
}

/// When an upload last handed bytes to the connection.
struct Progress(std::sync::Mutex<(Instant, Phase)>);

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Sending,
    /// Held by the user's speed limit, which is not a fault.
    Held,
    /// All is sent; the server takes its time with large files.
    Sent,
}

impl Progress {
    fn set(&self, phase: Phase) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), phase);
    }

    /// Resolves when the connection moved nothing for too long.
    async fn stalled(&self, quiet: Duration) {
        loop {
            let (since, phase) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let allowed = match phase {
                Phase::Sending => quiet,
                Phase::Sent => quiet * 5,
                Phase::Held => Duration::MAX,
            };
            if since.elapsed() >= allowed {
                return;
            }
            tokio::time::sleep((quiet / 10).max(Duration::from_millis(10))).await;
        }
    }
}

/// Streams the file through the gate. Never holds more than one chunk.
fn file_body(
    file: tokio::fs::File,
    size: u64,
    gate: Arc<dyn ByteGate>,
    stopped: Arc<AtomicBool>,
    progress: Arc<Progress>,
) -> reqwest::Body {
    let body = stream::try_unfold((file, size), move |(mut file, left)| {
        let (gate, stopped, progress) = (gate.clone(), stopped.clone(), progress.clone());
        async move {
            if left == 0 {
                return Ok(None);
            }
            let mut chunk = vec![0; CHUNK.min(usize::try_from(left).unwrap_or(CHUNK))];
            let read = file.read(&mut chunk).await?;
            if read == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
            }
            chunk.truncate(read);
            progress.set(Phase::Held);
            if gate.pass(read).await.is_err() {
                stopped.store(true, Ordering::Relaxed);
                return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
            }
            progress.set(if left == read as u64 { Phase::Sent } else { Phase::Sending });
            Ok(Some((Bytes::from(chunk), (file, left - read as u64))))
        }
    });
    reqwest::Body::wrap_stream(body)
}

#[async_trait]
impl PhotosApi for GooglePhotos {
    fn account(&self) -> &AccountId {
        &self.account
    }

    async fn validate(&self) -> Result<()> {
        self.find_by_hash(&[0; 20]).await.map(|_| ())
    }

    async fn sync_state(&self, sync_token: &str) -> Result<LibraryPage> {
        self.library(library::state_request(sync_token)).await
    }

    async fn initial_page(&self, resume_token: &str) -> Result<LibraryPage> {
        self.library(library::initial_page_request(resume_token)).await
    }

    async fn delta_page(&self, sync_token: &str, resume_token: &str) -> Result<LibraryPage> {
        self.library(library::delta_page_request(sync_token, resume_token)).await
    }

    async fn find_by_hash(&self, sha1: &[u8; 20]) -> Result<Option<String>> {
        let raw = self.post(paths::FIND_BY_HASH, messages::find_by_hash_request(sha1), Retry::Yes).await?;
        Ok(messages::parse_find_by_hash(&raw)?)
    }

    async fn upload(&self, path: &Path, size: u64, sha1: &[u8; 20], gate: Arc<dyn ByteGate>) -> Result<UploadReceipt> {
        // An uncommitted upload has no visible effect, so it can start over.
        // A new session is used each time: resuming a session is not
        // documented by any reference.
        let mut attempt = 0;
        loop {
            let session = self.upload_session(size, sha1).await?;
            let stopped = Arc::new(AtomicBool::new(false));
            let result = self
                .call(Retry::No, |token| {
                    let (gate, stopped, session) = (gate.clone(), stopped.clone(), session.clone());
                    let url = format!("{}{}", self.options.endpoints.upload, paths::UPLOAD);
                    // At least 2 KiB/s, plus time for the server to finalize.
                    let timeout = Duration::from_secs(600 + size / 2048);
                    async move {
                        let file = tokio::fs::File::open(path).await.map_err(|_| ApiError::LocalFile)?;
                        gate.restart();
                        let progress = Arc::new(Progress(std::sync::Mutex::new((Instant::now(), Phase::Sending))));
                        let request = self
                            .uploads
                            .put(url)
                            .query(&[("upload_id", &session)])
                            .timeout(timeout)
                            .bearer_auth(token)
                            .header(header::USER_AGENT, &self.user_agent)
                            .header(header::ACCEPT_LANGUAGE, self.credential.language())
                            .header(header::CONTENT_LENGTH, size)
                            .body(file_body(file, size, gate, stopped, progress.clone()));
                        let answer = async {
                            let response = request.send().await.map_err(|error| ApiError::from_reqwest(&error))?;
                            read_limited(check_status(response)?, 1 << 20).await
                        };
                        let raw = tokio::select! {
                            answer = answer => answer?,
                            () = progress.stalled(self.options.quiet) => return Err(ApiError::Network("timed out")),
                        };
                        Ok(UploadReceipt::parse(&raw)?)
                    }
                })
                .await;
            match result {
                _ if stopped.load(Ordering::Relaxed) => return Err(ApiError::Stopped),
                Err(error) if error.is_transient() && attempt + 1 < self.options.retry.attempts => {
                    tokio::time::sleep(self.options.retry.delay(attempt, &error)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    async fn commit(&self, commit: &CommitUpload) -> Result<String> {
        let body = messages::commit_request(&Commit {
            receipt: &commit.receipt,
            file_name: &commit.file_name,
            sha1: commit.sha1,
            modified_at_s: commit.modified_at_s,
            device: DeviceProfile::for_mode(commit.mode),
        });
        let raw = self.post(paths::CREATE_MEDIA_ITEMS, body, Retry::No).await?;
        Ok(messages::parse_commit_response(&raw)?)
    }

    async fn download_urls(&self, media_key: &str) -> Result<Vec<String>> {
        let raw = self.post(paths::PREPARE_DOWNLOAD, messages::download_request(media_key), Retry::Yes).await?;
        Ok(messages::parse_download_urls(&raw)?)
    }

    async fn open_download(&self, url: &str, offset: u64, split: bool) -> Result<Download> {
        let mut url = url::Url::parse(url).map_err(|_| ApiError::UntrustedHost)?;
        for _ in 0..=5 {
            self.options.endpoints.check_download(&url)?;
            // Signed address: no credentials are sent to the download hosts.
            let mut request = self.downloads.get(url.clone()).header(header::ACCEPT_ENCODING, "identity");
            if offset > 0 {
                request = request.header(header::RANGE, format!("bytes={offset}-"));
            }
            let response = request.send().await.map_err(|error| {
                let error = ApiError::from_reqwest(&error);
                self.options.signal(&error);
                error
            })?;
            if response.status().is_redirection() {
                let target = response.headers().get(header::LOCATION).and_then(|value| value.to_str().ok());
                url = target.and_then(|target| url.join(target).ok()).ok_or(ApiError::UntrustedHost)?;
                continue;
            }
            let response = check_status(response).inspect_err(|error| self.options.signal(error))?;
            let (start, total) = if response.status() == StatusCode::PARTIAL_CONTENT {
                let range = response.headers().get(header::CONTENT_RANGE).and_then(|value| value.to_str().ok());
                parse_content_range(range.unwrap_or_default()).ok_or(ProtocolError::Malformed("content range"))?
            } else {
                (0, response.content_length())
            };
            if start != 0 && start != offset {
                return Err(ProtocolError::Malformed("content range").into());
            }
            let split =
                total.filter(|_| split).and_then(|total| Some((total, self.parts.admit(total.checked_sub(start)?, &self.options)?)));
            if let Some((total, permit)) = split {
                let source = (self.downloads.clone(), self.options.clone(), url);
                let body = self.parts.body(permit, response, source, (start, total));
                return Ok(Download { offset: start, total: Some(total), body });
            }
            let body = response.bytes_stream().map(|chunk| chunk.map_err(|error| ApiError::from_reqwest(&error)));
            return Ok(Download { offset: start, total, body: body.boxed() });
        }
        Err(ApiError::UntrustedHost)
    }

    async fn thumbnail(&self, media_key: &str, width: u32, height: u32) -> Result<Bytes> {
        let key = percent_encoding::utf8_percent_encode(media_key, percent_encoding::NON_ALPHANUMERIC);
        let url = format!("{}/gpa/{key}=k-sg-w{width}-h{height}-rj-no", self.options.endpoints.thumbnails);
        self.call(Retry::Yes, |token| {
            let request =
                self.client.get(&url).timeout(self.options.request_timeout).bearer_auth(token).header(header::USER_AGENT, &self.user_agent);
            async move {
                let response = request.send().await.map_err(|error| ApiError::from_reqwest(&error))?;
                read_limited(check_status(response)?, 32 << 20).await
            }
        })
        .await
    }

    async fn create_album(&self, title: &str, media_keys: &[String]) -> Result<String> {
        let body = messages::create_album_request(title, media_keys, now_s() as i64);
        let raw = self.post(paths::CREATE_ALBUM, body, Retry::No).await?;
        Ok(messages::parse_create_album(&raw)?)
    }

    async fn add_to_album(&self, album_key: &str, media_keys: &[String]) -> Result<()> {
        let body = messages::add_to_album_request(album_key, media_keys, now_s() as i64);
        self.post(paths::ADD_TO_ALBUM, body, Retry::Yes).await.map(|_| ())
    }

    async fn trash(&self, dedup_keys: &[String]) -> Result<()> {
        self.post(paths::TRASH, messages::trash_request(dedup_keys), Retry::No).await.map(|_| ())
    }

    async fn restore(&self, dedup_keys: &[String]) -> Result<()> {
        self.post(paths::TRASH, messages::restore_request(dedup_keys), Retry::Yes).await.map(|_| ())
    }

    async fn delete_forever(&self, dedup_keys: &[String]) -> Result<()> {
        self.post(paths::TRASH, messages::delete_forever_request(dedup_keys), Retry::No).await.map(|_| ())
    }

    async fn set_caption(&self, dedup_key: &str, caption: &str) -> Result<()> {
        self.post(paths::SET_CAPTION, messages::set_caption_request(dedup_key, caption), Retry::Yes).await.map(|_| ())
    }

    async fn set_favorite(&self, dedup_key: &str, favorite: bool) -> Result<()> {
        self.post(paths::SET_FAVORITE, messages::set_favorite_request(dedup_key, favorite), Retry::Yes).await.map(|_| ())
    }

    async fn set_archived(&self, dedup_keys: &[String], archived: bool) -> Result<()> {
        self.post(paths::SET_ARCHIVED, messages::set_archived_request(dedup_keys, archived), Retry::Yes).await.map(|_| ())
    }
}

/// `bytes 100-199/200` → (100, Some(200)).
pub(crate) fn parse_content_range(text: &str) -> Option<(u64, Option<u64>)> {
    let (range, total) = text.strip_prefix("bytes ")?.split_once('/')?;
    let start = range.split_once('-')?.0.parse().ok()?;
    Some((start, total.parse().ok()))
}
