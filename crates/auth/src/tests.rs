use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::Ordering,
    thread,
    time::Instant,
};

const SOON: Duration = Duration::from_secs(5);

fn get(address: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(address.trim_start_matches("http://")).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok();
    reply
}

/// Waits for state `s` while `visits` are made to the port, one after another.
fn waiting(visits: &'static [&'static str]) -> (Result<String, AuthError>, Vec<String>) {
    let loopback = Loopback::open().unwrap();
    let address = loopback.address();
    let visitor = thread::spawn(move || visits.iter().map(|path| get(&address, path)).collect());
    let code = loopback.wait("s", SOON, &AtomicBool::new(false));
    (code, visitor.join().unwrap())
}

/// Answers one request with `status` and `body`, and gives back what it was sent.
fn token_server(status: &'static str, body: String) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/token", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (mut request, mut piece) = (Vec::new(), [0; 4096]);
        loop {
            let read = stream.read(&mut piece).unwrap();
            request.extend_from_slice(&piece[..read]);
            let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
            if let Some((head, sent)) = text.split_once("\r\n\r\n") {
                let length = head.split("content-length: ").nth(1);
                let length = length.map_or(0, |rest| rest.lines().next().unwrap().parse().unwrap());
                if sent.len() >= length || read == 0 {
                    break;
                }
            }
        }
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8(request).unwrap()
    });
    (address, server)
}

fn client(token_uri: String) -> ClientFile {
    ClientFile {
        client_id: "id".into(),
        client_secret: "secret".into(),
        auth_uri: "https://accounts.example/auth".into(),
        token_uri,
    }
}

fn granted(scope: &str) -> String {
    let who = URL_SAFE_NO_PAD.encode(r#"{"email":"someone@gmail.com"}"#);
    format!(
        r#"{{"access_token":"at","refresh_token":"rt-value","expires_in":3599,"scope":"{scope}","id_token":"h.{who}.s"}}"#
    )
}

fn sign_in_with(reply: String) -> (Result<(Account, RefreshToken), AuthError>, String, String) {
    sign_in_only(None, reply)
}

fn sign_in_only(only: Option<&str>, reply: String) -> (Result<(Account, RefreshToken), AuthError>, String, String) {
    let (uri, server) = token_server("200 OK", reply);
    let mut shown = String::new();
    let only = only.map(|address| Account { address: address.into() });
    let result = sign_in(&client(uri), only.as_ref(), &AtomicBool::new(false), |url| {
        shown = url.to_owned();
        let part = |name: &str| {
            let rest = url.split(&format!("{name}=")).nth(1).unwrap();
            rest.split('&').next().unwrap().to_owned()
        };
        let port = part("redirect_uri").rsplit("%3A").next().unwrap().to_owned();
        let path = format!("/?state={}&code=4%2Fcode", part("state"));
        thread::spawn(move || get(&format!("127.0.0.1:{port}"), &path));
    });
    (result, shown, server.join().unwrap())
}

#[test]
fn challenge_matches_rfc7636() {
    assert_eq!(
        pkce::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn random_is_long_and_never_the_same() {
    let (one, other) = (pkce::random(), pkce::random());
    assert_eq!(one.len(), 43);
    assert_ne!(one, other);
}

#[test]
fn redirect_gives_the_code() {
    let (code, replies) = waiting(&["/?state=s&code=4%2Fabc"]);
    assert_eq!(code, Ok("4/abc".into()));
    assert!(replies[0].contains("close this page"), "{}", replies[0]);
}

#[test]
fn another_state_is_refused() {
    assert_eq!(waiting(&["/?state=other&code=abc"]).0, Err(AuthError::WrongState));
}

#[test]
fn access_denied_is_denied() {
    assert_eq!(waiting(&["/?error=access_denied&state=s"]).0, Err(AuthError::Denied));
}

#[test]
fn a_favicon_request_is_ignored() {
    let (code, replies) = waiting(&["/favicon.ico", "/?state=s&code=abc"]);
    assert!(replies[0].starts_with("HTTP/1.1 404"));
    assert_eq!(code, Ok("abc".into()));
}

/// Browsers open connections ahead of time and say nothing on them.
#[test]
fn a_silent_connection_holds_nothing_up() {
    let loopback = Loopback::open().unwrap();
    let address = loopback.address();
    let _silent = TcpStream::connect(address.trim_start_matches("http://")).unwrap();
    let began = Instant::now();
    thread::spawn(move || get(&address, "/?state=s&code=abc"));
    assert_eq!(loopback.wait("s", SOON, &AtomicBool::new(false)), Ok("abc".into()));
    assert!(began.elapsed() < Duration::from_secs(1));
}

#[test]
fn waiting_ends() {
    let loopback = Loopback::open().unwrap();
    let cancel = AtomicBool::new(false);
    assert_eq!(loopback.wait("s", Duration::from_millis(50), &cancel), Err(AuthError::TimedOut));
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(loopback.wait("s", SOON, &cancel), Err(AuthError::Cancelled));
}

#[test]
fn signing_in_gives_the_account_and_token() {
    let (result, shown, sent) = sign_in_with(granted("openid https://mail.google.com/"));
    let (account, token) = result.unwrap();
    assert_eq!(account.address, "someone@gmail.com");
    assert_eq!(token.0, "rt-value");
    for part in ["code_challenge_method=S256", "access_type=offline", "prompt=consent", "response_type=code"] {
        assert!(shown.contains(part), "{shown}");
    }
    assert!(shown.contains("scope=https%3A%2F%2Fmail.google.com%2F%20openid%20email"), "{shown}");
    assert!(sent.contains("code=4%2Fcode"), "{sent}");
    // The verifier sent is the one the challenge shown was made from.
    let verifier = sent.split("code_verifier=").nth(1).unwrap().split('&').next().unwrap();
    assert!(shown.contains(&format!("code_challenge={}", pkce::challenge(verifier.trim()))));
}

/// Google lets people untick what they allow.
#[test]
fn signing_in_without_allowing_mail_is_denied() {
    assert_eq!(sign_in_with(granted("openid email")).0.err(), Some(AuthError::Denied));
}

/// Signing in again must not turn into someone else's mail.
#[test]
fn signing_in_again_takes_the_same_account_only() {
    let (result, shown, _) = sign_in_only(Some("other@gmail.com"), granted(MAIL));
    assert_eq!(result.err(), Some(AuthError::AnotherAccount("someone@gmail.com".into())));
    assert!(shown.contains("login_hint=other%40gmail.com"), "{shown}");
    assert!(sign_in_only(Some("Someone@gmail.com"), granted(MAIL)).0.is_ok());
}

#[test]
fn refreshing_gives_a_token_and_when_it_ends() {
    let (uri, server) = token_server("200 OK", r#"{"access_token":"at","expires_in":3600}"#.into());
    let token = refresh(&client(uri), &RefreshToken("rt".into())).unwrap();
    assert_eq!(token.secret(), "at");
    let left = token.expires_at - Instant::now();
    assert!(left > Duration::from_secs(3500) && left <= Duration::from_secs(3600));
    assert!(server.join().unwrap().contains("grant_type=refresh_token"));
}

#[test]
fn invalid_grant_is_revoked() {
    let (uri, _server) = token_server("400 Bad Request", r#"{"error":"invalid_grant"}"#.into());
    assert_eq!(refresh(&client(uri), &RefreshToken("rt".into())).err(), Some(AuthError::Revoked));
}

#[test]
fn a_server_error_may_pass() {
    let (uri, _server) = token_server("503 Service Unavailable", "busy".into());
    let error = refresh(&client(uri), &RefreshToken("rt".into())).err();
    assert!(matches!(error, Some(AuthError::Network(_))), "{error:?}");
}

#[test]
fn debug_hides_tokens() {
    let access = AccessToken::new("at-value".into(), Instant::now());
    let shown = format!("{:?} {access:?}", RefreshToken("rt-value".into()));
    assert_eq!(shown, "RefreshToken(..) AccessToken(..)");
}

#[test]
fn client_files() {
    let folder = std::env::temp_dir().join(format!("wayemail-auth-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("client.json");
    assert_eq!(ClientFile::read(&file).err(), Some(AuthError::NoClientFile));
    std::fs::write(&file, "{}").unwrap();
    assert_eq!(ClientFile::read(&file).err(), Some(AuthError::BadClientFile));
    std::fs::write(
        &file,
        r#"{"installed":{"client_id":"a","client_secret":"b","auth_uri":"c","token_uri":"d","project_id":"e"}}"#,
    )
    .unwrap();
    assert_eq!(ClientFile::read(&file).unwrap().token_uri, "d");
    std::fs::remove_dir_all(folder).ok();
}

/// Uses the real keyring of whoever runs it: `cargo test -- --ignored`.
#[test]
#[ignore = "needs a keyring"]
fn the_keyring_keeps_a_token() {
    let account = Account { address: "wayemail-test@example.invalid".into() };
    save(&account, &RefreshToken("one".into())).unwrap();
    save(&account, &RefreshToken("two".into())).unwrap();
    assert_eq!(load(&account).unwrap().unwrap().0, "two");
    forget(&account).unwrap();
    assert!(load(&account).unwrap().is_none());
}
