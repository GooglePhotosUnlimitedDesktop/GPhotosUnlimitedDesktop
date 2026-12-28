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
    for endpoint in [paths::CREATE_MEDIA_ITEMS, paths::TRASH_OR_RESTORE] {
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
    let download = client(&server).open_download(&format!("{}/file", server.uri()), 3).await.unwrap();
    assert_eq!((download.offset, download.total), (3, Some(6)));
    let body: Vec<_> = download.body.collect().await;
    assert_eq!(body.into_iter().map(Result::unwrap).collect::<Vec<_>>().concat(), b"def");
}

#[tokio::test]
async fn production_endpoints_refuse_foreign_download_hosts() {
    let client = GooglePhotos::new(Credential::parse(CREDENTIAL).unwrap(), HttpOptions::default()).unwrap();
    assert!(matches!(client.open_download("https://example.com/x", 0).await, Err(ApiError::UntrustedHost)));
}
