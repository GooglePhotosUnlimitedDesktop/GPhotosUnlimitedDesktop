//! Large downloads in several parts at once. One connection to a distant
//! server fills only a share of a fast line.

use crate::google::parse_content_range;
use crate::http::check_status;
use crate::{ApiError, HttpOptions, Result};
use bytes::Bytes;
use futures_util::stream::{self, BoxStream, StreamExt as _};
use reqwest::{Client, StatusCode, header};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

/// Parts of one file under way.
const AT_ONCE: usize = 4;
/// Files in parts at the same time, which bounds the memory. More files than
/// this fill the line by themselves.
const FILES: usize = 4;
const ATTEMPTS: u32 = 3;

pub(crate) struct Parts {
    files: Arc<Semaphore>,
    /// Off once a server answered a part with something else.
    works: Arc<AtomicBool>,
}

impl Default for Parts {
    fn default() -> Self {
        Self { files: Arc::new(Semaphore::new(FILES)), works: Arc::new(AtomicBool::new(true)) }
    }
}

/// Stops with the download that wanted it.
struct Task(JoinHandle<Result<Vec<Bytes>>>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Task {
    async fn finish(mut self) -> Result<Vec<Bytes>> {
        (&mut self.0).await.unwrap_or(Err(ApiError::Network("connection interrupted")))
    }
}

impl Parts {
    pub fn admit(&self, left: u64, options: &HttpOptions) -> Option<OwnedSemaphorePermit> {
        let wanted = left >= options.split_from && self.works.load(Ordering::Relaxed);
        wanted.then(|| self.files.clone().try_acquire_owned().ok()).flatten()
    }

    /// The bytes `start..total` in order. The answer already open gives the
    /// first part.
    pub fn body(
        &self,
        permit: OwnedSemaphorePermit,
        first: reqwest::Response,
        (client, options, url): (Client, HttpOptions, url::Url),
        (start, total): (u64, u64),
    ) -> BoxStream<'static, Result<Bytes>> {
        let size = (options.split_from / 8).max(1);
        let works = self.works.clone();
        let mut first = Some(first);
        let starts = std::iter::successors(Some(start), move |at| Some(at + size).filter(|at| *at < total));
        stream::iter(starts)
            .map(move |from| {
                let length = size.min(total - from);
                let task = match first.take() {
                    Some(answer) => tokio::spawn(read(answer, length)),
                    None => tokio::spawn(fetch(client.clone(), options.clone(), url.clone(), from, length, works.clone())),
                };
                Task(task).finish()
            })
            .buffered(AT_ONCE)
            .flat_map(move |part| {
                let _held = &permit;
                stream::iter(match part {
                    Ok(chunks) => chunks.into_iter().map(Ok).collect(),
                    Err(error) => vec![Err(error)],
                })
            })
            .boxed()
    }
}

/// Exactly `length` bytes; the rest of the answer is dropped.
async fn read(mut answer: reqwest::Response, length: u64) -> Result<Vec<Bytes>> {
    let (mut chunks, mut left) = (Vec::new(), length);
    while left > 0 {
        let chunk = answer.chunk().await.map_err(|error| ApiError::from_reqwest(&error))?;
        let mut chunk = chunk.ok_or(ApiError::Network("connection interrupted"))?;
        chunk.truncate(left.min(chunk.len() as u64) as usize);
        left -= chunk.len() as u64;
        chunks.push(chunk);
    }
    Ok(chunks)
}

async fn fetch(client: Client, options: HttpOptions, url: url::Url, from: u64, length: u64, works: Arc<AtomicBool>) -> Result<Vec<Bytes>> {
    let mut attempt = 0;
    loop {
        let once = async {
            let range = format!("bytes={from}-{}", from + length - 1);
            let request = client.get(url.clone()).header(header::ACCEPT_ENCODING, "identity").header(header::RANGE, range);
            let answer = check_status(request.send().await.map_err(|error| ApiError::from_reqwest(&error))?)?;
            let range = answer.headers().get(header::CONTENT_RANGE).and_then(|value| value.to_str().ok());
            let begins = range.and_then(parse_content_range).map(|(begins, _)| begins);
            if answer.status() != StatusCode::PARTIAL_CONTENT || begins != Some(from) {
                // The next attempt goes on from here in one piece.
                works.store(false, Ordering::Relaxed);
                return Err(ApiError::Network("connection interrupted"));
            }
            read(answer, length).await
        };
        match once.await {
            Err(error) if error.is_transient() => {
                options.signal(&error);
                attempt += 1;
                if attempt == ATTEMPTS || !works.load(Ordering::Relaxed) {
                    return Err(error);
                }
                tokio::time::sleep(options.retry.delay(attempt, &error)).await;
            }
            result => return result,
        }
    }
}
