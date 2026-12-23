//! The program as an administrator uses it: started as a process, spoken to over its streams.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

fn atlas(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_atlas"));
    c.env_clear().env("ATLAS_DATA_DIR", dir).env("ATLAS_LOG", "info").stdin(Stdio::null());
    c
}

fn run(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child =
        atlas(dir).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("the program starts");
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}
fn ok(dir: &Path, args: &[&str], input: &str) -> String {
    let o = run(dir, args, input);
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}
fn refused(dir: &Path, args: &[&str], input: &str) -> String {
    let o = run(dir, args, input);
    assert!(!o.status.success(), "{args:?} was accepted: {}", String::from_utf8_lossy(&o.stdout));
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A running server that contacts nobody. It is ended with the test.
struct Running(Child, String);
impl Running {
    fn start(dir: &Path, args: &[&str]) -> Self {
        let mut c = atlas(dir);
        c.args(["serve", "--offline", "--addr", "127.0.0.1:0"]).args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        // The log may go to either stream.
        let (tx, rx) = std::sync::mpsc::channel();
        let streams: [Box<dyn std::io::Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
        for stream in streams {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if let Some((_, address)) = line.split_once("listening on http://") {
                        let _ = tx.send(address.trim().to_owned());
                    }
                }
            });
        }
        let address = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the server says where it listens");
        Running(child, address)
    }
    async fn status(&self, path: &str) -> u16 {
        reqwest::get(format!("http://{}{path}", self.1)).await.unwrap().status().as_u16()
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn it_does_not_open_itself_to_other_computers_by_accident() {
    let d = tempfile::tempdir().unwrap();
    let why = refused(d.path(), &["serve", "--addr", "0.0.0.0:0"], "");
    assert!(why.contains("without --public-url there are no accounts to protect it"), "{why}");
    let why = refused(d.path(), &["serve", "--addr", "0.0.0.0:0", "--public-url", "example.org"], "");
    assert!(why.contains("must start with https://"), "{why}");
}

#[test]
fn people_are_managed_without_passwords_in_arguments_or_output() {
    let d = tempfile::tempdir().unwrap();
    assert!(refused(d.path(), &["users", "add", "ada", "--role", "admin"], "short\n").contains("12"));
    ok(d.path(), &["users", "add", "ada", "--role", "admin"], "a long enough password\n");
    ok(d.path(), &["users", "add", "bob"], "another good password\n");
    let list = ok(d.path(), &["users", "list"], "");
    assert!(list.contains("ada") && list.contains("bob") && list.contains("viewer") && !list.contains("password"), "{list}");
    ok(d.path(), &["users", "password", "bob"], "a changed long password\n");
    ok(d.path(), &["users", "remove", "bob"], "");
    refused(d.path(), &["users", "remove", "ada"], "");
    assert!(ok(d.path(), &["users", "list"], "").contains("ada"), "the last administrator stays");
}

#[test]
fn a_key_is_shown_once_and_can_be_revoked() {
    let d = tempfile::tempdir().unwrap();
    let made = ok(d.path(), &["keys", "create", "script", "--scope", "data:read", "--source", "usgs-earthquakes"], "");
    let secret = made.split_whitespace().find(|w| w.trim_matches('"').starts_with("atlas_")).expect("the secret").trim_matches(['"', ',']);
    let list = ok(d.path(), &["keys", "list"], "");
    assert!(list.contains("script") && !list.contains(secret), "{list}");
    let id = list.split_whitespace().next().unwrap();
    ok(d.path(), &["keys", "revoke", id], "");
    assert!(ok(d.path(), &["keys", "list"], "").contains("revoked"));
    refused(d.path(), &["keys", "create", "x", "--scope", "everything"], "");
}

#[tokio::test]
async fn a_backup_is_made_while_it_runs_and_restored_only_when_it_does_not() {
    let d = tempfile::tempdir().unwrap();
    let copy = d.path().join("copy.db");
    let copy = copy.to_str().unwrap();
    ok(d.path(), &["users", "add", "ada", "--role", "admin"], "a long enough password\n");
    {
        let server = Running::start(d.path(), &[]);
        assert_eq!((server.status("/api/v1/health").await, server.status("/api/v1/sources").await), (200, 200));
        ok(d.path(), &["health", "--addr", &server.1], "");
        ok(d.path(), &["backup", copy], "");
        assert!(refused(d.path(), &["restore", copy], "").contains("the server is running"));
    }
    refused(d.path(), &["health", "--addr", "127.0.0.1:9"], "");
    ok(d.path(), &["users", "add", "later"], "another good password\n");
    assert!(ok(d.path(), &["restore", copy], "").contains("previous database is kept"));
    let list = ok(d.path(), &["users", "list"], "");
    assert!(list.contains("ada") && !list.contains("later"), "{list}");

    let fresh = tempfile::tempdir().unwrap();
    let said = ok(&fresh.path().join("new"), &["restore", copy], "");
    assert!(!said.contains("previous"), "there was none: {said}");
}

#[tokio::test]
async fn with_accounts_nothing_is_answered_without_one() {
    let d = tempfile::tempdir().unwrap();
    let server = Running::start(d.path(), &["--public-url", "http://localhost:1"]);
    assert_eq!((server.status("/api/v1/health").await, server.status("/api/v1/sources").await), (200, 401));
}

#[test]
fn offline_means_no_request_and_the_description_is_complete() {
    let d = tempfile::tempdir().unwrap();
    let api: Value = serde_json::from_str(&ok(d.path(), &["openapi"], "")).unwrap();
    assert!(api["openapi"].as_str().unwrap().starts_with("3.1") && api["paths"].as_object().unwrap().len() > 40);
    let sources = ok(d.path(), &["sources"], "");
    // Everything waits for its first data, except for what waits for somebody to read its conditions.
    for l in sources.lines() {
        let waits = ["aircraft-world\t", "london-cameras\t", "nyc-cameras\t"].iter().any(|id| l.starts_with(id));
        let state = if waits { "DISABLED" } else { "PENDING" };
        assert!(l.contains(&format!("{state}\t0 records")), "{sources}");
    }
    assert!(sources.lines().count() > 20, "{sources}");
}
