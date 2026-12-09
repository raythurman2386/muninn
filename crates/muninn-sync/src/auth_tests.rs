//! Sign-in flows against loopback fixtures. No browser is opened: a fake
//! opener plays the person and follows the redirect.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use crate::auth::{
    BrowserOpener, LoopbackRedirect, NOT_SIGNED_IN_PAGE, PendingRedirect, RedirectFlow,
    SIGNED_IN_PAGE, SignInEvents, browser_command, github_device_sign_in, google_sign_in,
    google_sign_in_public_with,
};
use crate::clients::GoogleOAuthClient;
use crate::drive::{self, DriveClient, OAuthRedirect};
use crate::error::SyncError;
use crate::github::GitHubClient;
use crate::http::{CancelToken, RecordingSleeper, ReqwestTransport};
use crate::secret::{Secret, TokenSet};
use crate::testkit::{ScriptedServer, json_reply};

#[derive(Default)]
struct Events {
    codes: Vec<(String, String)>,
    waiting: Vec<String>,
    failed: Vec<String>,
}

impl SignInEvents for Arc<Mutex<Events>> {
    fn device_code(&mut self, user_code: &str, verification_uri: &str) {
        self.lock()
            .unwrap()
            .codes
            .push((user_code.to_owned(), verification_uri.to_owned()));
    }
    fn waiting_for_browser(&mut self, url: &str) {
        self.lock().unwrap().waiting.push(url.to_owned());
    }
    fn browser_failed(&mut self, url: &str, _error: &SyncError) {
        self.lock().unwrap().failed.push(url.to_owned());
    }
}

/// Records the URL and, for Google, answers the redirect like a browser
/// would after consent.
struct FakeBrowser {
    opened: Mutex<Vec<String>>,
    redirect: Option<fn(&str, &str) -> String>,
    /// The page each redirect got back, once the listener answers it.
    pages: Mutex<Vec<std::thread::JoinHandle<String>>>,
}

impl FakeBrowser {
    fn google(redirect: fn(&str, &str) -> String) -> Self {
        Self {
            opened: Mutex::new(Vec::new()),
            redirect: Some(redirect),
            pages: Mutex::new(Vec::new()),
        }
    }

    /// Pages the browser has fully received so far.
    fn finished_pages(&self) -> usize {
        self.pages
            .lock()
            .unwrap()
            .iter()
            .filter(|page| page.is_finished())
            .count()
    }

    fn pages(&self) -> Vec<String> {
        std::mem::take(&mut *self.pages.lock().unwrap())
            .into_iter()
            .map(|page| page.join().unwrap())
            .collect()
    }
}

impl BrowserOpener for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), SyncError> {
        self.opened.lock().unwrap().push(url.to_owned());
        if let Some(answer) = self.redirect {
            let parsed = url::Url::parse(url).unwrap();
            let get = |name: &str| {
                parsed
                    .query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.into_owned())
                    .unwrap()
            };
            let target = answer(&get("redirect_uri"), &get("state"));
            let page = std::thread::spawn(move || http_get(&target).unwrap_or_default());
            self.pages.lock().unwrap().push(page);
        }
        Ok(())
    }
}

fn http_get(url: &str) -> std::io::Result<String> {
    let parsed = url::Url::parse(url).unwrap();
    let host = parsed.host_str().unwrap();
    let port = parsed.port().unwrap();
    let target = match parsed.query() {
        Some(query) => format!("{}?{query}", parsed.path()),
        None => parsed.path().to_owned(),
    };
    // The listener is bound before the browser is "opened", but a loaded macOS
    // runner can still lose the first connect; retry briefly rather than lose
    // the one redirect the sign-in is waiting for.
    let mut last_error = None;
    for _ in 0..50 {
        match std::net::TcpStream::connect((host, port)) {
            Ok(mut stream) => {
                stream.set_read_timeout(Some(Duration::from_secs(10)))?;
                write!(
                    stream,
                    "GET {target} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
                )?;
                let mut out = String::new();
                stream.read_to_string(&mut out)?;
                return Ok(out);
            }
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    Err(last_error.unwrap())
}

#[test]
fn browser_opens_only_https_urls_without_a_shell() {
    let (program, args) = browser_command("https://github.com/login/device").unwrap();
    assert_eq!(args.last().unwrap(), "https://github.com/login/device");
    if cfg!(target_os = "macos") {
        assert_eq!(program, "open");
    } else if cfg!(windows) {
        assert_eq!(program, "rundll32");
        assert_eq!(args[0], "url.dll,FileProtocolHandler");
    } else {
        assert_eq!(program, "xdg-open");
    }
    for bad in [
        "http://example.com",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "--help",
        "",
        "https://",
        "ms-settings:privacy",
    ] {
        assert!(browser_command(bad).is_err(), "{bad} must be refused");
    }
}

#[test]
fn loopback_redirect_checks_state_and_ignores_other_paths() {
    let redirect = LoopbackRedirect::bind().unwrap();
    let uri = redirect.redirect_uri();
    assert!(uri.starts_with("http://127.0.0.1:") && uri.ends_with("/callback"));
    let base = uri.trim_end_matches("/callback").to_owned();
    let favicon = format!("{base}/favicon.ico");
    let good = format!("{uri}?code=the-code&state=s1");
    let worker = std::thread::spawn(move || {
        let missing = http_get(&favicon).unwrap();
        assert!(missing.starts_with("HTTP/1.1 404"));
        http_get(&good).unwrap()
    });
    let answer = redirect
        .wait("s1", &CancelToken::new(), Duration::from_secs(5))
        .unwrap();
    assert_eq!(answer.redirect.code, "the-code");
    answer.finish(true);
    assert!(worker.join().unwrap().contains("You can close this tab"));

    // A request with someone else's state (or none) gets a 400 and the
    // listener keeps waiting; the real answer that follows still signs in.
    let redirect = LoopbackRedirect::bind().unwrap();
    let uri = redirect.redirect_uri();
    let worker = std::thread::spawn(move || {
        let mut replies = Vec::new();
        for query in [
            "code=x&state=forged",
            "error=access_denied&state=forged",
            "error=access_denied",
            "code=x",
            "state=s5",
        ] {
            replies.push(http_get(&format!("{uri}?{query}")).unwrap());
        }
        replies.push(http_get(&format!("{uri}?code=real&state=s5")).unwrap());
        replies
    });
    let answer = redirect
        .wait("s5", &CancelToken::new(), Duration::from_secs(5))
        .expect("a forged answer must not abort the sign-in");
    assert_eq!(answer.redirect.code, "real");
    answer.finish(true);
    let replies = worker.join().unwrap();
    for reply in &replies[..5] {
        assert!(reply.starts_with("HTTP/1.1 400 Bad Request"), "{reply}");
    }
    assert!(replies[5].starts_with("HTTP/1.1 200 OK"), "{}", replies[5]);

    // This attempt's own error (the person declined) still ends the wait.
    let redirect = LoopbackRedirect::bind().unwrap();
    let url = format!("{}?error=access_denied&state=s3", redirect.redirect_uri());
    std::thread::spawn(move || http_get(&url));
    let error = redirect
        .wait("s3", &CancelToken::new(), Duration::from_secs(5))
        .unwrap_err();
    assert!(matches!(error, SyncError::Auth { .. }), "{error}");

    let redirect = LoopbackRedirect::bind().unwrap();
    let error = redirect
        .wait("s4", &CancelToken::new(), Duration::from_millis(100))
        .unwrap_err();
    assert!(matches!(error, SyncError::Auth { .. }), "{error}");
    let cancel = CancelToken::new();
    cancel.cancel();
    let error = redirect
        .wait("s4", &cancel, Duration::from_secs(5))
        .unwrap_err();
    assert!(matches!(error, SyncError::Cancelled), "{error}");
}

#[test]
fn loopback_redirect_answers_through_the_redirect_flow_seam() {
    let redirect = LoopbackRedirect::bind().unwrap();
    let uri = <LoopbackRedirect as RedirectFlow>::redirect_uri(&redirect);
    assert_eq!(uri, redirect.redirect_uri(), "the seam adds no new URI");

    // A forged state is not this attempt's answer; the trait wait keeps
    // waiting and the real code still completes the sign-in.
    let forged = format!("{uri}?code=forged&state=other");
    let good = format!("{uri}?code=trait-code&state=seam");
    let worker = std::thread::spawn(move || {
        let refused = http_get(&forged).unwrap();
        let answered = http_get(&good).unwrap();
        (refused, answered)
    });
    let pending = <LoopbackRedirect as RedirectFlow>::wait(
        &redirect,
        "seam",
        &CancelToken::new(),
        Duration::from_secs(5),
    )
    .expect("the real answer arrives after the forged one");
    assert_eq!(pending.redirect().code, "trait-code");
    <LoopbackRedirect as RedirectFlow>::finish(&redirect, pending, false);
    let (refused, answered) = worker.join().unwrap();
    assert!(refused.starts_with("HTTP/1.1 400 Bad Request"), "{refused}");
    assert!(answered.starts_with("HTTP/1.1 200 OK"), "{answered}");
    assert!(
        answered.contains(NOT_SIGNED_IN_PAGE),
        "finish(false) shows the failure page: {answered}"
    );
}

#[test]
fn the_public_code_exchange_accepts_a_code_without_a_secret() {
    let server = ScriptedServer::spawn(|request| {
        if request.method == "POST" && request.path == "/token" {
            let pairs: std::collections::BTreeMap<String, String> =
                form_urlencoded::parse(&request.body).into_owned().collect();
            if pairs.contains_key("client_secret")
                || pairs.get("grant_type").map(String::as_str) != Some("authorization_code")
                || pairs.get("code").map(String::as_str) != Some("android-code")
                || pairs.get("code_verifier").map(String::as_str) != Some("verifier")
            {
                return json_reply(400, json!({"error": "invalid_request"}));
            }
            return json_reply(
                200,
                json!({"access_token": "ya29.android", "refresh_token": "1//android", "expires_in": 3599, "scope": drive::DRIVE_SCOPE}),
            );
        }
        json_reply(404, json!({}))
    })
    .unwrap();
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    for id in ["", "   "] {
        let error = client
            .exchange_code_public(id, "com.example:/callback", "code", "verifier")
            .expect_err("no client id");
        assert!(matches!(error, SyncError::Config { .. }), "{error}");
    }
    assert!(
        server.recorded().is_empty(),
        "an unconfigured client sends nothing"
    );
    let token = client
        .exchange_code_public(
            "39034215624-android.apps.googleusercontent.com",
            "com.googleusercontent.apps.39034215624-android:/oauth2redirect",
            "android-code",
            "verifier",
        )
        .expect("a public client's code exchange");
    assert_eq!(token.access.expose(), "ya29.android");
    assert_eq!(
        token.refresh.as_ref().map(Secret::expose),
        Some("1//android")
    );

    let recorded = server.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/token");
    assert!(
        !recorded[0].body_str().contains("client_secret"),
        "{}",
        recorded[0].body_str()
    );
}

#[test]
fn a_refused_public_code_exchange_is_auth_and_names_the_code() {
    let (server, _calls) = fixed_token_server(
        400,
        json!({"error": "invalid_grant", "error_description": "Malformed auth code."}),
    );
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    let error = client
        .exchange_code_public(
            "client.apps.googleusercontent.com",
            "com.example:/cb",
            "c",
            "v",
        )
        .expect_err("invalid_grant");
    assert!(matches!(error, SyncError::Auth { .. }), "{error}");
    let text = error.to_string();
    assert!(text.contains("sign-in code"), "{text}");
    assert!(text.contains("Malformed auth code."), "{text}");
}

const ANDROID_CLIENT_ID: &str = "39034215624-android.apps.googleusercontent.com";

/// A redirect that hands the flow a fixed answer without a listener.
struct ReadyRedirect {
    uri: &'static str,
    redirect: OAuthRedirect,
}

struct ReadyPending(OAuthRedirect);

impl PendingRedirect for ReadyPending {
    fn redirect(&self) -> &OAuthRedirect {
        &self.0
    }

    fn finish(self, _signed_in: bool) {}
}

impl RedirectFlow for ReadyRedirect {
    type Pending = ReadyPending;

    fn redirect_uri(&self) -> String {
        self.uri.to_owned()
    }

    fn wait(
        &self,
        _expected_state: &str,
        _cancel: &CancelToken,
        _timeout: Duration,
    ) -> Result<Self::Pending, SyncError> {
        Ok(ReadyPending(self.redirect.clone()))
    }
}

/// A redirect whose answer is a fixed query, parsed by the real OAuth parser
/// before any code can reach the exchange.
struct QueryRedirect(&'static str);

impl RedirectFlow for QueryRedirect {
    type Pending = ReadyPending;

    fn redirect_uri(&self) -> String {
        "com.googleusercontent.apps.test:/oauth2redirect".to_owned()
    }

    fn wait(
        &self,
        expected_state: &str,
        _cancel: &CancelToken,
        _timeout: Duration,
    ) -> Result<Self::Pending, SyncError> {
        let query = match self.0 {
            "error" => format!("state={expected_state}&error=access_denied"),
            _ => "state=other&code=forged".to_owned(),
        };
        drive::parse_oauth_redirect(&query, expected_state).map(ReadyPending)
    }
}

#[test]
fn public_sign_in_sends_no_client_secret_and_stores_on_success() {
    let server = ScriptedServer::spawn(|request| {
        if request.method == "POST" && request.path == "/token" {
            let pairs: std::collections::BTreeMap<String, String> =
                form_urlencoded::parse(&request.body).into_owned().collect();
            if pairs.contains_key("client_secret")
                || pairs.get("client_id").map(String::as_str) != Some(ANDROID_CLIENT_ID)
                || pairs.get("grant_type").map(String::as_str) != Some("authorization_code")
                || pairs.get("code").map(String::as_str) != Some("consented")
                || pairs
                    .get("code_verifier")
                    .is_none_or(|verifier| verifier.len() < 43)
                || pairs.get("redirect_uri").map(String::as_str)
                    != Some("com.googleusercontent.apps.test:/oauth2redirect")
            {
                return json_reply(400, json!({"error": "invalid_request"}));
            }
            return json_reply(
                200,
                json!({"access_token": "ya29.public", "refresh_token": "1//public", "expires_in": 3599, "scope": drive::DRIVE_SCOPE}),
            );
        }
        json_reply(404, json!({}))
    })
    .unwrap();
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    let browser = FakeBrowser {
        opened: Mutex::new(Vec::new()),
        redirect: None,
        pages: Mutex::new(Vec::new()),
    };
    let mut sink = Arc::new(Mutex::new(Events::default()));
    let mut stored = Vec::new();
    let token = google_sign_in_public_with(
        &client,
        ANDROID_CLIENT_ID,
        &ReadyRedirect {
            uri: "com.googleusercontent.apps.test:/oauth2redirect",
            redirect: OAuthRedirect {
                code: "consented".to_owned(),
                picked_file_ids: Vec::new(),
            },
        },
        &browser,
        &mut sink,
        Duration::from_secs(5),
        &mut |token: &TokenSet| {
            stored.push(token.access.expose().to_owned());
            Ok(())
        },
    )
    .expect("a public client's sign-in");
    assert_eq!(stored, vec!["ya29.public".to_owned()]);
    assert_eq!(token.access.expose(), "ya29.public");
    assert_eq!(
        token.refresh.as_ref().map(Secret::expose),
        Some("1//public")
    );

    let recorded = server.recorded();
    assert_eq!(recorded.len(), 1);
    assert!(
        !recorded[0].body_str().contains("client_secret"),
        "a public client must never send a secret: {}",
        recorded[0].body_str()
    );
    let opened = browser.opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1);
    let url = url::Url::parse(&opened[0]).unwrap();
    assert_eq!(url.host_str(), Some("accounts.google.com"));
    let query: std::collections::BTreeMap<String, String> =
        url.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], ANDROID_CLIENT_ID);
    assert_eq!(
        query["redirect_uri"],
        "com.googleusercontent.apps.test:/oauth2redirect"
    );
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["scope"], drive::DRIVE_SCOPE);
}

#[test]
fn public_sign_in_refusals_never_reach_the_store() {
    for (case, expected) in [
        ("wrong-state", "oauth state did not match"),
        ("error", "access_denied"),
    ] {
        let (server, calls) = fixed_token_server(200, json!({}));
        let sleeper = RecordingSleeper::default();
        let client = drive_client_for(&server, &sleeper);
        let browser = FakeBrowser {
            opened: Mutex::new(Vec::new()),
            redirect: None,
            pages: Mutex::new(Vec::new()),
        };
        let mut sink = Arc::new(Mutex::new(Events::default()));
        let mut stores = 0;
        let error = google_sign_in_public_with(
            &client,
            ANDROID_CLIENT_ID,
            &QueryRedirect(case),
            &browser,
            &mut sink,
            Duration::from_secs(5),
            &mut |_: &TokenSet| {
                stores += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(error, SyncError::Auth { .. }), "{error}");
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!(*calls.lock().unwrap(), 0, "no token request");
        assert_eq!(stores, 0, "nothing is stored without an answer");
    }
}

#[test]
fn google_sign_in_uses_pkce_the_consent_host_and_a_loopback_redirect() {
    let server = ScriptedServer::spawn(|request| {
        if request.method == "POST" && request.path == "/token" {
            let body = request.body_str();
            let pairs: std::collections::BTreeMap<String, String> =
                form_urlencoded::parse(body.as_bytes()).into_owned().collect();
            if pairs.get("client_secret").map(String::as_str) != Some(TEST_SECRET) {
                return json_reply(
                    400,
                    json!({"error": "invalid_request", "error_description": "client_secret is missing."}),
                );
            }
            if pairs.get("grant_type").map(String::as_str) != Some("authorization_code")
                || pairs.get("code").map(String::as_str) != Some("consented")
                || pairs.get("code_verifier").is_none_or(|v| v.len() < 43)
                || !pairs
                    .get("redirect_uri")
                    .is_some_and(|uri| uri.starts_with("http://127.0.0.1:"))
            {
                return json_reply(400, json!({"error": "invalid_grant"}));
            }
            return json_reply(
                200,
                json!({"access_token": "ya29.test", "refresh_token": "1//refresh", "expires_in": 3599, "scope": drive::DRIVE_SCOPE}),
            );
        }
        json_reply(404, json!({}))
    })
    .unwrap();
    let sleeper = RecordingSleeper::default();
    let client = DriveClient {
        api_base: server.base(),
        upload_base: server.base(),
        oauth_base: server.base(),
        auth_base: "https://accounts.google.com".to_owned(),
        transport: ReqwestTransport::for_tests(&["127.0.0.1"]).unwrap(),
        cancel: CancelToken::new(),
        sleeper: &sleeper,
        request_timeout: Duration::from_secs(5),
    };
    let browser = FakeBrowser::google(consent);
    let events = Arc::new(Mutex::new(Events::default()));
    let mut sink = Arc::clone(&events);
    let mut stored = Vec::new();
    let token = google_sign_in(
        &client,
        &test_client(),
        &browser,
        &mut sink,
        Duration::from_secs(30),
        &mut |token: &TokenSet| {
            // The tab must still be waiting while the token is stored.
            std::thread::sleep(Duration::from_millis(200));
            stored.push((token.access.expose().to_owned(), browser.finished_pages()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        stored,
        vec![("ya29.test".to_owned(), 0)],
        "stored once, before the browser was told anything"
    );
    let pages = browser.pages();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains(SIGNED_IN_PAGE), "{}", pages[0]);
    assert_eq!(token.access.expose(), "ya29.test");
    assert_eq!(token.refresh.as_ref().unwrap().expose(), "1//refresh");
    assert!(token.expires_unix_ms.unwrap() > crate::secret::now_unix_ms());
    let opened = browser.opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1);
    let url = url::Url::parse(&opened[0]).unwrap();
    assert_eq!(url.host_str(), Some("accounts.google.com"));
    assert_eq!(url.path(), "/o/oauth2/v2/auth");
    let query: std::collections::BTreeMap<String, String> =
        url.query_pairs().into_owned().collect();
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["scope"], drive::DRIVE_SCOPE);
    assert!(query["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert_eq!(events.lock().unwrap().waiting, opened);
}

#[test]
fn github_device_sign_in_polls_at_the_server_interval_and_records_the_login() {
    let polls = Arc::new(Mutex::new(0u32));
    let polls_in_server = Arc::clone(&polls);
    let server = ScriptedServer::spawn(move |request| {
        if request.path.contains("/login/device/code") {
            return json_reply(
                200,
                json!({"device_code": "dev", "user_code": "WDJB-MJHT", "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 5}),
            );
        }
        if request.path.contains("/login/oauth/access_token") {
            let mut polls = polls_in_server.lock().unwrap();
            *polls += 1;
            return match *polls {
                1 => json_reply(200, json!({"error": "authorization_pending"})),
                2 => json_reply(200, json!({"error": "slow_down", "interval": 10})),
                _ => json_reply(
                    200,
                    json!({"access_token": "ghu_x", "refresh_token": "ghr_y", "expires_in": 28800, "token_type": "bearer"}),
                ),
            };
        }
        if request.path == "/user" {
            return json_reply(200, json!({"login": "raymond"}));
        }
        json_reply(404, json!({}))
    })
    .unwrap();
    let sleeper = RecordingSleeper::default();
    let client = GitHubClient {
        api_base: server.base(),
        oauth_base: server.base(),
        transport: ReqwestTransport::for_tests(&["127.0.0.1"]).unwrap(),
        cancel: CancelToken::new(),
        sleeper: &sleeper,
        request_timeout: Duration::from_secs(5),
    };
    let browser = FakeBrowser {
        opened: Mutex::new(Vec::new()),
        redirect: None,
        pages: Mutex::new(Vec::new()),
    };
    let events = Arc::new(Mutex::new(Events::default()));
    let mut sink = Arc::clone(&events);
    let token = github_device_sign_in(&client, "Iv1.client", &browser, &mut sink).unwrap();
    assert_eq!(token.account, "raymond");
    assert_eq!(token.refresh.as_ref().unwrap().expose(), "ghr_y");
    assert_eq!(
        events.lock().unwrap().codes,
        vec![(
            "WDJB-MJHT".to_owned(),
            "https://github.com/login/device".to_owned()
        )]
    );
    assert_eq!(
        *browser.opened.lock().unwrap(),
        vec!["https://github.com/login/device".to_owned()]
    );
    // The transport may retry a transient read with short backoff sleeps (50 ms,
    // 100 ms) before a request lands; those are not device-poll intervals. Keep
    // the assertion on the server-driven waits, which are all at least 1 s.
    let delays = sleeper.delays.lock().unwrap().clone();
    let polls: Vec<Duration> = delays
        .into_iter()
        .filter(|delay| *delay >= Duration::from_secs(1))
        .collect();
    assert_eq!(
        polls,
        vec![
            Duration::from_secs(5),
            Duration::from_secs(5),
            Duration::from_secs(10)
        ]
    );
}

#[test]
fn github_device_code_that_expires_stops_polling() {
    let server = ScriptedServer::spawn(|request| {
        if request.path.contains("/login/device/code") {
            return json_reply(
                200,
                json!({"device_code": "dev", "user_code": "AAAA-BBBB", "verification_uri": "https://github.com/login/device", "expires_in": 20, "interval": 5}),
            );
        }
        json_reply(200, json!({"error": "authorization_pending"}))
    })
    .unwrap();
    let sleeper = RecordingSleeper::default();
    let client = GitHubClient {
        api_base: server.base(),
        oauth_base: server.base(),
        transport: ReqwestTransport::for_tests(&["127.0.0.1"]).unwrap(),
        cancel: CancelToken::new(),
        sleeper: &sleeper,
        request_timeout: Duration::from_secs(5),
    };
    let browser = FakeBrowser {
        opened: Mutex::new(Vec::new()),
        redirect: None,
        pages: Mutex::new(Vec::new()),
    };
    let mut sink = Arc::new(Mutex::new(Events::default()));
    let error = github_device_sign_in(&client, "Iv1.client", &browser, &mut sink).unwrap_err();
    assert!(matches!(error, SyncError::Auth { .. }), "{error}");
    let polls = sleeper
        .delays
        .lock()
        .unwrap()
        .iter()
        .filter(|delay| **delay >= Duration::from_secs(1))
        .count();
    assert_eq!(polls, 4, "20 s at 5 s per poll");
}

#[test]
fn keys_and_pkce_values_are_fresh_full_length_randomness() {
    let keys: std::collections::BTreeSet<String> = (0..64)
        .map(|_| {
            crate::tailnet::new_shared_key()
                .unwrap()
                .expose()
                .to_owned()
        })
        .collect();
    assert_eq!(keys.len(), 64);
    for key in &keys {
        // 32 bytes base64url without padding.
        assert_eq!(key.len(), 43);
        let raw =
            base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, key).unwrap();
        assert_eq!(raw.len(), 32);
    }
    let pkce = drive::new_pkce("http://127.0.0.1:1/callback").unwrap();
    assert_eq!(pkce.verifier.len(), 43, "RFC 7636 asks for 43-128 chars");
    assert_ne!(
        pkce.state,
        drive::new_pkce("http://127.0.0.1:1/callback")
            .unwrap()
            .state
    );
}

const TEST_SECRET: &str = "test-only-google-secret";

fn test_client() -> GoogleOAuthClient {
    GoogleOAuthClient {
        id: "client.apps.googleusercontent.com".to_owned(),
        secret: Secret::new(TEST_SECRET),
    }
}

fn consent(redirect_uri: &str, state: &str) -> String {
    format!(
        "{redirect_uri}?state={state}&code=consented&scope={}",
        drive::DRIVE_SCOPE
    )
}

/// A token endpoint that always answers `status` with `body`, counting calls.
fn fixed_token_server(
    status: u16,
    body: serde_json::Value,
) -> (crate::testkit::ScriptedServer, Arc<Mutex<u32>>) {
    let calls = Arc::new(Mutex::new(0u32));
    let seen = Arc::clone(&calls);
    let server = ScriptedServer::spawn(move |request| {
        if request.method == "POST" && request.path == "/token" {
            *seen.lock().unwrap() += 1;
            return json_reply(status, body.clone());
        }
        json_reply(404, json!({}))
    })
    .unwrap();
    (server, calls)
}

fn drive_client_for<'a>(
    server: &crate::testkit::ScriptedServer,
    sleeper: &'a RecordingSleeper,
) -> DriveClient<'a, ReqwestTransport> {
    DriveClient {
        api_base: server.base(),
        upload_base: server.base(),
        oauth_base: server.base(),
        auth_base: "https://accounts.google.com".to_owned(),
        transport: ReqwestTransport::for_tests(&["127.0.0.1"]).unwrap(),
        cancel: CancelToken::new(),
        sleeper,
        request_timeout: Duration::from_secs(5),
    }
}

#[test]
fn google_exchange_failure_shows_a_failure_page_and_stores_nothing() {
    // Google's real answer when the token request carries no secret.
    let (server, calls) = fixed_token_server(
        400,
        json!({"error": "invalid_request", "error_description": "client_secret is missing."}),
    );
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    let browser = FakeBrowser::google(consent);
    let mut sink = Arc::new(Mutex::new(Events::default()));
    let mut stores = 0;
    let error = google_sign_in(
        &client,
        &test_client(),
        &browser,
        &mut sink,
        Duration::from_secs(30),
        &mut |_: &TokenSet| {
            stores += 1;
            Ok(())
        },
    )
    .unwrap_err();
    assert_eq!(*calls.lock().unwrap(), 1);
    assert_eq!(stores, 0, "nothing is stored when the exchange fails");
    assert!(matches!(error, SyncError::Auth { .. }), "{error}");
    assert_eq!(
        error.to_string(),
        "Authentication needed: client_secret is missing.",
        "Google's reason stays readable"
    );
    let pages = browser.pages();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains(NOT_SIGNED_IN_PAGE), "{}", pages[0]);
    assert!(!pages[0].contains(SIGNED_IN_PAGE), "{}", pages[0]);
}

#[test]
fn google_store_failure_shows_a_failure_page() {
    let (server, _calls) = fixed_token_server(
        200,
        json!({"access_token": "ya29.test", "refresh_token": "1//refresh", "expires_in": 3599, "scope": drive::DRIVE_SCOPE}),
    );
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    let browser = FakeBrowser::google(consent);
    let mut sink = Arc::new(Mutex::new(Events::default()));
    let error = google_sign_in(
        &client,
        &test_client(),
        &browser,
        &mut sink,
        Duration::from_secs(30),
        &mut |_: &TokenSet| {
            Err(SyncError::Credentials {
                detail: "the keyring is locked".to_owned(),
            })
        },
    )
    .unwrap_err();
    assert!(matches!(error, SyncError::Credentials { .. }), "{error}");
    let pages = browser.pages();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains(NOT_SIGNED_IN_PAGE), "{}", pages[0]);
    assert!(!pages[0].contains(SIGNED_IN_PAGE), "{}", pages[0]);
}

#[test]
fn google_sign_in_without_a_secret_fails_closed_before_the_browser() {
    let (server, calls) = fixed_token_server(200, json!({}));
    let sleeper = RecordingSleeper::default();
    let client = drive_client_for(&server, &sleeper);
    let browser = FakeBrowser::google(consent);
    let mut sink = Arc::new(Mutex::new(Events::default()));
    let no_secret = GoogleOAuthClient {
        id: "client.apps.googleusercontent.com".to_owned(),
        secret: Secret::new(""),
    };
    let mut stores = 0;
    let error = google_sign_in(
        &client,
        &no_secret,
        &browser,
        &mut sink,
        Duration::from_secs(2),
        &mut |_: &TokenSet| {
            stores += 1;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(error, SyncError::Config { .. }), "{error}");
    assert!(
        browser.opened.lock().unwrap().is_empty(),
        "no browser opened"
    );
    assert!(browser.pages().is_empty(), "no page served");
    assert_eq!(*calls.lock().unwrap(), 0, "no token request");
    assert_eq!(stores, 0);

    // The exchange itself refuses to send a request without a secret.
    let error = client
        .exchange_code(
            &no_secret,
            "http://127.0.0.1:9/callback",
            "code",
            "verifier",
        )
        .unwrap_err();
    assert!(matches!(error, SyncError::Config { .. }), "{error}");
    assert_eq!(*calls.lock().unwrap(), 0);
}
