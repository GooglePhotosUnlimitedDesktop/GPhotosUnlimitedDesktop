//! The HTTP client against a local mock server. No Google account is involved.

use domain::StorageMode;
use futures_util::StreamExt as _;
use photos_client::*;
use photos_protocol::endpoints as paths;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wiremock::matchers::{header, header_exists, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const CREDENTIAL: &str = "androidId=1&Email=a%40example.com&Token=master&client_sig=s&callerSig=s&service=x&lang=en_US";

fn options(server: &MockServer) -> HttpOptions {
    HttpOptions {
        endpoints: Endpoints::single_host(&server.uri()),
        retry: RetryPolicy { attempts: 3, base_delay: Duration::from_millis(1), max_delay: Duration::from_millis(5) },
        request_timeout: Duration::from_millis(500),
        ..Default::default()
    }
}

fn client(server: &MockServer) -> GooglePhotos {
    GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), options(server)).unwrap()
}

/// Answers sign-ins with bearer tokens `t1`, `t2`, …
async fn mount_auth(server: &MockServer) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    Mock::given(method("POST"))
        .and(path(paths::AUTH))
        .respond_with(move |_: &Request| {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            ResponseTemplate::new(200).set_body_string(format!("Auth=t{n}\nExpiry=99999999999\n"))
        })
        .mount(server)
        .await;
    count
}

/// `{1:{2:{2:{1:"KEY"}}}}`
fn found(key: &str) -> Vec<u8> {
    photos_protocol::mask::encode(&serde_json::json!({"1": {"2": {"2": {"1": key}}}}))
}

#[tokio::test]
async fn setup_token_becomes_a_credential() {
    let server = MockServer::start().await;
    Mock::given(path(paths::AUTH))
        .respond_with(ResponseTemplate::new(200).set_body_string("Token=aas_et/x\nEmail=me@example.com\n"))
        .mount(&server)
        .await;
    let credential = exchange_setup_token("oauth_token=oauth2_4/abcdefghijklmnop", &options(&server)).await.unwrap();
    assert_eq!(credential.email(), "me@example.com");
    let short = exchange_setup_token("short", &options(&server)).await;
    assert_eq!(short.unwrap_err(), ApiError::Auth(AuthError::InvalidToken));
}

#[tokio::test]
async fn a_refused_setup_token_says_why() {
    for (status, body, reason) in [
        (403, "Error=BadAuthentication\n", ApiError::Auth(AuthError::InvalidToken)),
        (400, "Error=MissingDroidguard\n", ApiError::Auth(AuthError::DeviceRejected)),
        (400, "", ApiError::Http(400)),
    ] {
        let server = MockServer::start().await;
        Mock::given(path(paths::AUTH)).respond_with(ResponseTemplate::new(status).set_body_string(body)).mount(&server).await;
        let refused = exchange_setup_token("oauth2_4/abcdefghijklmnop", &options(&server)).await;
        assert_eq!(refused.unwrap_err(), reason);
    }
}

#[tokio::test]
async fn refused_sign_in_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(path(paths::AUTH))
        .respond_with(ResponseTemplate::new(403).set_body_string("Error=BadAuthentication\n"))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(client(&server).validate().await, Err(ApiError::Auth(AuthError::Rejected)));
}

#[tokio::test]
async fn expired_session_is_renewed_once() {
    let server = MockServer::start().await;
    let sign_ins = mount_auth(&server).await;
    Mock::given(path(paths::FIND_BY_HASH))
        .and(header("authorization", "Bearer t1"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(path(paths::FIND_BY_HASH))
        .and(header("authorization", "Bearer t2"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(found("K")))
        .mount(&server)
        .await;
    assert_eq!(client(&server).find_by_hash(&[1; 20]).await, Ok(Some("K".into())));
    assert_eq!(sign_ins.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn parallel_calls_share_one_sign_in() {
    let server = MockServer::start().await;
    let sign_ins = mount_auth(&server).await;
    Mock::given(path(paths::FIND_BY_HASH)).respond_with(ResponseTemplate::new(200)).mount(&server).await;
    let client = client(&server);
    let results = futures_util::future::join_all((0..20).map(|_| client.find_by_hash(&[1; 20]))).await;
    assert!(results.into_iter().all(|r| r == Ok(None)));
    assert_eq!(sign_ins.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rate_limits_and_server_errors_are_retried_and_signalled() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    for status in [429, 500] {
        Mock::given(path(paths::FIND_BY_HASH)).respond_with(ResponseTemplate::new(status)).up_to_n_times(1).mount(&server).await;
    }
    Mock::given(path(paths::FIND_BY_HASH)).respond_with(ResponseTemplate::new(200).set_body_bytes(found("K"))).mount(&server).await;
    let signals = Arc::new(Mutex::new(Vec::new()));
    let sink = signals.clone();
    let options = HttpOptions { on_signal: Some(Arc::new(move |s| sink.lock().unwrap().push(s))), ..options(&server) };
    let client = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), options).unwrap();
    assert_eq!(client.find_by_hash(&[1; 20]).await, Ok(Some("K".into())));
    assert_eq!(*signals.lock().unwrap(), [Signal::RateLimited, Signal::ServerError]);
}

#[tokio::test]
async fn timeouts_are_reported() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(path(paths::FIND_BY_HASH)).respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5))).mount(&server).await;
    assert_eq!(client(&server).find_by_hash(&[1; 20]).await, Err(ApiError::Network("timed out")));
}

#[tokio::test]
async fn http_200_with_a_foreign_body_is_not_success() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(path(paths::CREATE_MEDIA_ITEMS))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>hello</html>"))
        .expect(1)
        .mount(&server)
        .await;
    let receipt = photos_protocol::messages::UploadReceipt::parse(&[8, 2, 0x12, 1, 9]).unwrap();
    let commit = CommitUpload { receipt, file_name: "a".into(), sha1: [0; 20], modified_at_s: 0, mode: StorageMode::Original };
    assert!(matches!(client(&server).commit(&commit).await, Err(ApiError::Protocol(_))));
}

#[tokio::test]
async fn ambiguous_commits_and_trashes_are_sent_once() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    for endpoint in [paths::CREATE_MEDIA_ITEMS, paths::TRASH] {
        Mock::given(path(endpoint)).respond_with(ResponseTemplate::new(503)).expect(1).mount(&server).await;
    }
    let receipt = photos_protocol::messages::UploadReceipt::parse(&[8, 2, 0x12, 1, 9]).unwrap();
    let commit = CommitUpload { receipt, file_name: "a".into(), sha1: [0; 20], modified_at_s: 0, mode: StorageMode::Original };
    let client = client(&server);
    assert_eq!(client.commit(&commit).await, Err(ApiError::Http(503)));
    assert_eq!(client.trash(&["d".into()]).await, Err(ApiError::Http(503)));
}

#[tokio::test]
async fn upload_streams_the_file_and_restarts_after_an_error() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("POST"))
        .and(path(paths::UPLOAD))
        .and(header_exists("X-Goog-Hash"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-GUploader-UploadID", "session"))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path(paths::UPLOAD)).respond_with(ResponseTemplate::new(500)).up_to_n_times(1).mount(&server).await;
    let content: Vec<u8> = (0..700_000u32).map(|i| i as u8).collect();
    let expected = content.clone();
    Mock::given(method("PUT"))
        .and(path(paths::UPLOAD))
        .respond_with(move |request: &Request| {
            assert_eq!(request.body, expected);
            ResponseTemplate::new(200).set_body_bytes([8, 2, 0x12, 1, 9])
        })
        .mount(&server)
        .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), &content).unwrap();
    client(&server).upload(file.path(), content.len() as u64, &[0; 20], Arc::new(NoGate)).await.unwrap();
}

struct StopAt(AtomicUsize);

#[async_trait::async_trait]
impl ByteGate for StopAt {
    async fn pass(&self, _: usize) -> std::result::Result<(), Stopped> {
        if self.0.fetch_sub(1, Ordering::SeqCst) == 0 { Err(Stopped) } else { Ok(()) }
    }
}

#[tokio::test]
async fn upload_can_be_stopped() {
    let server = MockServer::start().await;
    mount_auth(&server).await;
    Mock::given(method("POST"))
        .and(path(paths::UPLOAD))
        .respond_with(ResponseTemplate::new(200).insert_header("X-GUploader-UploadID", "session"))
        .mount(&server)
        .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), vec![0; 2 << 20]).unwrap();
    let gate = Arc::new(StopAt(AtomicUsize::new(2)));
    assert_eq!(client(&server).upload(file.path(), 2 << 20, &[0; 20], gate).await, Err(ApiError::Stopped));
}

#[tokio::test]
async fn downloads_send_no_token_and_resume() {
    let server = MockServer::start().await;
    Mock::given(path("/file"))
        .respond_with(|request: &Request| {
            assert!(!request.headers.contains_key("authorization"));
            assert_eq!(request.headers["range"], "bytes=3-");
            ResponseTemplate::new(206).insert_header("Content-Range", "bytes 3-5/6").set_body_bytes(*b"def")
        })
        .mount(&server)
        .await;
    let download = client(&server).open_download(&format!("{}/file", server.uri()), 3, true).await.unwrap();
    assert_eq!((download.offset, download.total), (3, Some(6)));
    let body: Vec<_> = download.body.collect().await;
    assert_eq!(body.into_iter().map(Result::unwrap).collect::<Vec<_>>().concat(), b"def");
}

#[tokio::test]
async fn production_endpoints_refuse_foreign_download_hosts() {
    let client = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), HttpOptions::default()).unwrap();
    assert!(matches!(client.open_download("https://example.com/x", 0, true).await, Err(ApiError::UntrustedHost)));
}

/// A server that answers the start of an upload and then treats the file as
/// `file` says. Returns its address and how many files were begun.
async fn upload_server(
    file: fn(tokio::net::TcpStream, usize) -> futures_util::future::BoxFuture<'static, ()>,
) -> (String, Arc<AtomicUsize>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (address, begun) = (format!("http://{}", listener.local_addr().unwrap()), Arc::new(AtomicUsize::new(0)));
    let count = begun.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let count = count.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                if head.starts_with(b"POST") {
                    let answer = "HTTP/1.1 200 OK\r\nX-GUploader-UploadID: s\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(answer.as_bytes()).await.unwrap();
                    // Closing with unread bytes would reset the answer.
                    let _ = tokio::time::timeout(Duration::from_millis(50), stream.read(&mut [0; 256])).await;
                } else {
                    let nth = count.fetch_add(1, Ordering::SeqCst);
                    file(stream, nth).await;
                }
            });
        }
    });
    (address, begun)
}

/// Passes a chunk every now and then, like a slow line.
struct Slow(Duration);

#[async_trait::async_trait]
impl ByteGate for Slow {
    async fn pass(&self, _: usize) -> std::result::Result<(), Stopped> {
        tokio::time::sleep(self.0).await;
        Ok(())
    }
}

#[tokio::test]
async fn a_long_upload_is_not_cut_while_it_moves() {
    let auth = MockServer::start().await;
    mount_auth(&auth).await;
    let (address, begun) = upload_server(|mut stream, _| {
        Box::pin(async move {
            use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
            // 12 MiB/s, however small the reads are: the connection
            // itself is what takes long.
            let mut left = 24 << 20;
            let mut part = vec![0; 1 << 20];
            while left > 0 {
                let read = stream.read(&mut part).await.unwrap();
                left -= read;
                tokio::time::sleep(Duration::from_secs_f64(read as f64 / f64::from(12 << 20))).await;
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n\x08\x02\x12\x01\x09").await.unwrap();
        })
    })
    .await;
    let mut options = HttpOptions { quiet: Duration::from_secs(1), ..options(&auth) };
    options.endpoints.upload = address;
    let api = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), options).unwrap();
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(24 << 20).unwrap();
    let start = std::time::Instant::now();
    let sent = api.upload(file.path(), 24 << 20, &[0; 20], Arc::new(Slow(Duration::from_millis(5)))).await;
    assert!(start.elapsed() > Duration::from_secs(1), "longer than the allowed silence: {:?}", start.elapsed());
    sent.unwrap();
    assert_eq!(begun.load(Ordering::SeqCst), 1, "it never starts over");
}

#[tokio::test]
async fn an_upload_that_stops_moving_is_given_up() {
    let auth = MockServer::start().await;
    mount_auth(&auth).await;
    let (address, begun) = upload_server(|stream, _| {
        Box::pin(async move {
            // Never reads, never answers, never closes.
            tokio::time::sleep(Duration::from_secs(60)).await;
            drop(stream);
        })
    })
    .await;
    let mut options = HttpOptions { quiet: Duration::from_millis(200), ..options(&auth) };
    options.endpoints.upload = address;
    let api = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), options).unwrap();
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(64 << 20).unwrap();
    let sent = tokio::time::timeout(Duration::from_secs(20), api.upload(file.path(), 64 << 20, &[0; 20], Arc::new(NoGate))).await;
    assert_eq!(sent.expect("it gives up by itself"), Err(ApiError::Network("timed out")));
    assert_eq!(begun.load(Ordering::SeqCst), 3, "each attempt starts over");
}

/// Serves `content`, whole or by range, and notes the ranges asked for.
async fn mount_file(server: &MockServer, content: Vec<u8>, ranges: bool, broken: usize) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (seen, failures) = (asked.clone(), Mutex::new(broken));
    Mock::given(method("GET"))
        .and(path("/large"))
        .respond_with(move |request: &Request| {
            let Some(range) = request.headers.get("range").map(|v| v.to_str().unwrap().to_owned()) else {
                return ResponseTemplate::new(200).set_body_bytes(content.clone());
            };
            seen.lock().unwrap().push(range.clone());
            if !ranges && !range.ends_with('-') {
                return ResponseTemplate::new(200).set_body_bytes(content.clone());
            }
            let mut left = failures.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return ResponseTemplate::new(503);
            }
            let (from, to) = range.strip_prefix("bytes=").unwrap().split_once('-').unwrap();
            let from: usize = from.parse().unwrap();
            let to = to.parse().map_or(content.len(), |to: usize| to + 1);
            ResponseTemplate::new(206)
                .insert_header("Content-Range", format!("bytes {from}-{}/{}", to - 1, content.len()))
                .set_body_bytes(&content[from..to])
        })
        .mount(server)
        .await;
    asked
}

async fn collect(mut download: Download) -> std::result::Result<Vec<u8>, ApiError> {
    let mut all = Vec::new();
    while let Some(chunk) = download.body.next().await {
        all.extend_from_slice(&chunk?);
    }
    Ok(all)
}

#[tokio::test]
async fn a_large_download_comes_in_parts_and_in_order() {
    let content: Vec<u8> = (0..1_000_003u32).map(|i| (i * 7 + i / 251) as u8).collect();
    let server = MockServer::start().await;
    // Two parts fail once and are asked for again.
    let asked = mount_file(&server, content.clone(), true, 2).await;
    let api = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), HttpOptions { split_from: 400_000, ..options(&server) }).unwrap();
    let url = format!("{}/large", server.uri());
    let download = api.open_download(&url, 0, true).await.unwrap();
    assert_eq!((download.offset, download.total), (0, Some(1_000_003)));
    assert!(collect(download).await.unwrap() == content);
    assert_eq!(asked.lock().unwrap().len(), 20 + 2, "20 parts after the first, and two repeats");
    // Resumed in the middle, also in parts.
    let resumed = api.open_download(&url, 300_001, true).await.unwrap();
    assert_eq!(resumed.offset, 300_001);
    assert!(collect(resumed).await.unwrap() == content[300_001..]);
    // A small rest is one request.
    asked.lock().unwrap().clear();
    assert!(collect(api.open_download(&url, 900_000, true).await.unwrap()).await.unwrap() == content[900_000..]);
    assert_eq!(*asked.lock().unwrap(), ["bytes=900000-"]);
    // So is a file whose parts nothing could prove.
    asked.lock().unwrap().clear();
    assert!(collect(api.open_download(&url, 0, false).await.unwrap()).await.unwrap() == content);
    assert!(asked.lock().unwrap().len() <= 1);
}

#[tokio::test]
async fn a_server_without_parts_gets_one_request_the_next_time() {
    let content = vec![5; 1_000_000];
    let server = MockServer::start().await;
    mount_file(&server, content.clone(), false, 0).await;
    let api = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), HttpOptions { split_from: 400_000, ..options(&server) }).unwrap();
    let url = format!("{}/large", server.uri());
    let first = collect(api.open_download(&url, 0, true).await.unwrap()).await;
    assert_eq!(first, Err(ApiError::Network("connection interrupted")), "never mixes in wrong bytes");
    assert!(collect(api.open_download(&url, 0, true).await.unwrap()).await.unwrap() == content);
}
