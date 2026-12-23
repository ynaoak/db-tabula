//! `connections.toml` through the real binary: what an earlier version wrote is
//! encrypted by the next command, and the password still reaches the server.
//!
//! Every child gets either a throwaway key in its own environment or no way to
//! a credential store, so nothing here depends on the machine or touches the
//! developer's keychain.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output};

/// 32 zero bytes.
const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const OTHER_KEY: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA=";
const PASSWORD: &str = "hunter2 @:/é";
const ENCODED: &str = "hunter2%20%40%3A%2F%C3%A9";

struct Dir(PathBuf);

impl Dir {
    fn new(test: &str, connections: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbt-secrets-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("connections.toml"), connections).unwrap();
        Dir(dir)
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.0.join("connections.toml")).unwrap()
    }

    fn run(&self, key: Option<&str>, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_db-tabula"));
        command
            .args(args)
            .env("DB_TABULA_CONFIG_DIR", &self.0)
            .env("DB_TABULA_CONNECTIONS", self.0.join("connections.toml"))
            // No Secret Service, whatever this machine has.
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env_remove("DB_TABULA_SECRET_KEY");
        if let Some(key) = key {
            command.env("DB_TABULA_SECRET_KEY", key);
        }
        command.output().unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A PostgreSQL server that asks for the password in the clear, hands it over
/// and hangs up.
fn password_server() -> (u16, std::thread::JoinHandle<String>) {
    fn message(client: &mut TcpStream) -> Vec<u8> {
        let mut length = [0; 4];
        client.read_exact(&mut length).unwrap();
        let mut body = vec![0; u32::from_be_bytes(length) as usize - 4];
        client.read_exact(&mut body).unwrap();
        body
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        message(&mut client);
        client.write_all(b"R\0\0\0\x08\0\0\0\x03").unwrap();
        client.read_exact(&mut [0]).unwrap();
        let password = message(&mut client);
        String::from_utf8(password[..password.len() - 1].to_vec()).unwrap()
    });
    (port, server)
}

fn postgres(port: u16) -> String {
    format!(
        "# my servers\n[pg]\ntype = \"postgres\"\n\
         url = \"postgres://ada:{ENCODED}@127.0.0.1:{port}/db?sslmode=disable\"\n"
    )
}

#[test]
fn an_old_file_is_encrypted_and_its_password_still_reaches_the_server() {
    let (port, server) = password_server();
    let dir = Dir::new("upgrade", &postgres(port));

    let list = dir.run(Some(KEY), &["conn", "list"]);
    assert!(list.status.success());
    assert_eq!(stderr(&list), "");
    assert!(stdout(&list).contains(&format!("ada@127.0.0.1:{port}/db")));
    assert!(!stdout(&list).contains("sealed.v1"));
    let text = dir.text();
    assert!(!text.contains("hunter2"), "{text}");
    assert!(text.starts_with("# my servers\n[pg]\n"), "{text}");
    assert!(text.contains("postgres://ada:sealed.v1.envkey."), "{text}");

    dir.run(Some(KEY), &["conn", "test", "pg"]);
    assert_eq!(server.join().unwrap(), PASSWORD);
    assert_eq!(dir.text(), text);
}

#[test]
fn with_another_key_it_refuses_to_connect_and_loses_nothing() {
    // Nobody listens there, nor is anybody to be asked.
    let dir = Dir::new("other-key", &postgres(1));
    dir.run(Some(KEY), &["conn", "list"]);
    let text = dir.text();

    let test = dir.run(Some(OTHER_KEY), &["conn", "test", "pg"]);
    assert!(!test.status.success());
    let error = stderr(&test);
    assert!(error.contains("enter it again"), "{error}");
    assert!(!error.contains("sealed.v1"), "{error}");

    let add = ["conn", "add", "x", "--type", "sqlite", "--path", "x.db"];
    assert!(dir.run(Some(OTHER_KEY), &add).status.success());
    let token = text.split(['@', '\n']).find(|s| s.contains("sealed.v1"));
    assert!(dir.text().contains(token.unwrap()));
}

/// Elsewhere there is always a credential store, which a test must not use.
#[cfg(target_os = "linux")]
#[test]
fn with_nowhere_to_keep_a_key_an_old_file_works_with_a_warning() {
    let (port, server) = password_server();
    let old = postgres(port);
    let dir = Dir::new("no-key", &old);

    let list = dir.run(None, &["conn", "list"]);
    assert!(list.status.success());
    let warning = stderr(&list);
    assert_eq!(warning.matches("are not encrypted").count(), 1, "{warning}");
    assert!(warning.contains("DB_TABULA_SECRET_KEY"), "{warning}");
    assert!(!warning.contains("hunter2"), "{warning}");
    assert!(!stdout(&list).contains("not encrypted"));

    dir.run(None, &["conn", "test", "pg"]);
    assert_eq!(server.join().unwrap(), PASSWORD);
    assert_eq!(dir.text(), old);

    // A new password is refused, everything else is possible.
    let add = |url: &str| {
        let args = ["conn", "add", "new", "--type", "postgres", "--url", url];
        dir.run(None, &args)
    };
    let refused = add("postgres://u:n3w@h/db");
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("nothing was saved"));
    assert!(!stderr(&refused).contains("n3w"));
    assert_eq!(dir.text(), old);
    assert!(add("postgres://u@h/db").status.success());
    assert!(dir.run(None, &["conn", "remove", "new"]).status.success());
    assert!(dir.text().contains(ENCODED));
}
