use std::fs;
use std::path::PathBuf;

use super::super::{load_from, save_to, split_sql_url};
use super::*;
use crate::secret_box::testing::FakeSealer;

/// Stands for a password in the tests: must never be found in a file.
const MARK: &str = "S3CRET";

struct File(PathBuf);

impl File {
    /// `connections.toml` in a directory of its own.
    fn new(test: &str, text: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("db-tabula-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("connections.toml");
        if !text.is_empty() {
            fs::write(&path, text).unwrap();
        }
        File(path)
    }

    fn text(&self) -> String {
        fs::read_to_string(&self.0).unwrap()
    }

    fn load(&self, sealer: &dyn Sealer) -> (Store, Option<String>) {
        load_from(&self.0, sealer).unwrap()
    }

    fn save(&self, store: &Store, sealer: &dyn Sealer) -> Result<Option<String>> {
        save_to(&self.0, store, sealer)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn pg(url: &str) -> SavedConnection {
    Connection::Postgres { url: url.into() }.into()
}

fn url(saved: &SavedConnection) -> &str {
    match &saved.profile {
        Connection::Postgres { url }
        | Connection::Mysql { url }
        | Connection::Sqlserver { url } => url,
        _ => panic!("no url"),
    }
}

async fn connect_error(saved: &SavedConnection) -> String {
    match saved.build(None).await {
        Ok(_) => panic!("connected"),
        Err(e) => e.to_string(),
    }
}

/// Every kind of secret, as a released version wrote it, with the comments and
/// the unknown key of someone who edits the file by hand.
const LEGACY: &str = r#"# mine
[d1]
type = "d1"
account_id = "acct"
database_id = "db-uuid"
api_token = "S3CRET-d1" # expires in May

[ms]
type = "sqlserver"
url = "Server=tcp:h,1433;Database=d;User Id=sa;Password=S3CRET-ms;Encrypt=true"

[my]
type = "mysql"
url = 'mysql://root:S3CRET%40my@h/db?ssl-mode=REQUIRED'
colour = "red"

[pg]
type = "postgres"
url = "postgres://ada:S3CRET-pg@h:5432/db?sslmode=require&sslpassword=S3CRET-key"
group = "Production"

[pg.ssh]
hops = [
    { host = "b1", user = "ada", auth = { method = "keyfile", path = "/k", passphrase = "S3CRET-pass" } },
    { host = "b2", user = "bob", auth = { method = "password", password = "S3CRET-hop" } },
]

[scratch]
type = "sqlite"
path = "/tmp/x.db"
"#;

// -- Taking strings apart ----------------------------------------------------

/// Sealed and opened again, and checks what must hold for any string at all.
fn round_trip(syntax: Syntax, text: &str) -> String {
    let sealer = FakeSealer::new();
    let sealed = seal_parts(syntax, text, |s| sealer.seal(s)).unwrap();
    let opened = replace_parts(syntax, &sealed, |s| sealer.open(s)).unwrap();
    assert_eq!(opened, text, "through {sealed}");
    sealed
}

#[test]
fn only_the_password_of_a_url_is_sealed() {
    for (text, before, after) in [
        (
            "postgres://u:S3CRET@h:5432/db",
            "postgres://u:",
            "@h:5432/db",
        ),
        ("postgres://u:S3%40CRET@h/db", "postgres://u:", "@h/db"),
        ("mysql://:S3CRET@h/db?a=b", "mysql://:", "@h/db?a=b"),
        ("postgres://u:a:S3CRET@h", "postgres://u:", "@h"),
        ("postgres://u:パスS3CRET@h/db", "postgres://u:", "@h/db"),
        (
            "postgres://u@h/db?password=S3CRET",
            "postgres://u@h/db?password=",
            "",
        ),
        (
            "postgres://h/db?PassWord=S3CRET&x=1",
            "postgres://h/db?PassWord=",
            "&x=1",
        ),
        (
            "postgres://h/db?p%61ssword=S3CRET",
            "postgres://h/db?p%61ssword=",
            "",
        ),
        (
            "postgres://h/db?sslpassword=S3CRET",
            "postgres://h/db?sslpassword=",
            "",
        ),
    ] {
        let sealed = round_trip(Syntax::Url, text);
        let token = sealed
            .strip_prefix(before)
            .and_then(|s| s.strip_suffix(after));
        assert!(token.is_some_and(is_sealed), "{text} became {sealed}");
    }
}

#[test]
fn a_url_without_a_secret_is_not_touched() {
    for text in [
        "",
        "postgres://h/db",
        "postgres://u@h:5432/db?sslmode=verify-full&sslrootcert=/run/secrets/ca.pem",
        "postgres://u:@h/db",
        "mysql://h?ssl-key=/home/me/key.pem&",
    ] {
        assert_eq!(round_trip(Syntax::Url, text), text);
    }
}

#[test]
fn only_the_password_of_an_ado_string_is_sealed() {
    for (text, before, after) in [
        ("Server=h;Password=S3CRET;", "Server=h;Password=", ";"),
        ("pwd = S3CRET ; Server=h", "pwd =", "; Server=h"),
        ("Server=h;PWD=S3CRET==", "Server=h;PWD=", ""),
    ] {
        let sealed = round_trip(Syntax::Ado, text);
        let token = sealed
            .strip_prefix(before)
            .and_then(|s| s.strip_suffix(after));
        assert!(token.is_some_and(is_sealed), "{text} became {sealed}");
    }
    let without = "Server=tcp:h,1433;Database=d;Integrated Security=true;;";
    assert_eq!(round_trip(Syntax::Ado, without), without);
}

#[test]
fn a_string_that_cannot_be_taken_apart_is_sealed_whole() {
    for text in [
        "postgres://u:S3/CRET@h/db",
        "postgres://u:1?S3CRET@h/db",
        "postgres://u:1#S3CRET@h/db",
        "postgres://u:S3CRET",
        "postgres:u:S3CRET@h/db",
        "postgres://u%3AS3CRET@h/db",
        "postgres://h/db?S3CRET",
        "postgres://h/db?options=password%3DS3CRET",
        " postgres://u:S3CRET@h/db",
        "postgres://u:S3\tCRET@h/db",
        "u:S3CRET@h",
        "S3CRET",
    ] {
        assert!(is_sealed(&round_trip(Syntax::Url, text)), "{text}");
    }
    for text in [
        "Server=h;Password='S3;CRET'",
        "Server=h;Password=\"S3;CRET\"",
        "Server=h;Password={S3;CRET}",
        "Server=h;Password=a;S3CRET",
        "Server=h Password=S3CRET",
        "jdbc:sqlserver://h;password=S3CRET",
        "S3CRET",
    ] {
        assert!(is_sealed(&round_trip(Syntax::Ado, text)), "{text}");
    }
}

/// Anything may be around the password and in it, and still it must not reach
/// the file, and must come back unchanged.
#[test]
fn no_password_survives_in_any_awkward_string() {
    let bits = [
        "",
        "@",
        ":",
        "/",
        "?",
        "#",
        "&",
        "=",
        ";",
        "%",
        "%40",
        "%3a",
        "%zz",
        "'",
        "\"",
        "{",
        "}",
        " ",
        "\t",
        "\n",
        "\\",
        "[",
        "]",
        ",",
        "+",
        "é",
        "パス",
        "sealed.v1.",
        "sealed.v1.test.AAAA",
        "://",
        "a",
        "1",
    ];
    let mut seed = 1_u64;
    let mut pick = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        bits[(seed >> 33) as usize % bits.len()]
    };
    for _ in 0..20_000 {
        let password = format!("{}{}{MARK}{}{}", pick(), pick(), pick(), pick());
        let (a, b) = (pick(), pick());
        // The character that ends the value may be in it: what follows is then
        // another parameter, to the driver as well.
        for (syntax, text, end) in [
            (
                Syntax::Url,
                format!("postgres://u{a}:{password}@h{b}/db"),
                None,
            ),
            (
                Syntax::Url,
                format!("mysql://h/db{a}?x=1&password={password}"),
                Some('&'),
            ),
            (
                Syntax::Ado,
                format!("Server=h{a};Password={password};A=b{b}"),
                Some(';'),
            ),
            (Syntax::Opaque, password.clone(), None),
        ] {
            let sealed = round_trip(syntax, &text);
            if !end.is_some_and(|end| password.contains(end)) {
                assert!(!sealed.contains(MARK), "{text} became {sealed}");
            }
        }
    }
}

// -- Files from before -------------------------------------------------------

#[test]
fn loading_seals_an_old_file_and_changes_nothing_else() {
    let file = File::new("upgrade", LEGACY);
    let sealer = FakeSealer::new();
    let (store, unprotected) = file.load(&sealer);
    assert_eq!(unprotected, None);
    assert_eq!(store, toml::from_str(LEGACY).unwrap());

    let text = file.text();
    assert!(!text.contains(MARK), "{text}");
    assert_eq!(text.matches("sealed.v1.test.").count(), 7);
    let mut restored = text.clone();
    for token in text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
        .filter(|s| is_sealed(s))
    {
        restored = restored.replace(token, &sealer.open(token).unwrap());
    }
    assert_eq!(restored, LEGACY.replace('\'', "\""));

    // Nothing left to do.
    assert_eq!(file.load(&sealer), (store, None));
    assert_eq!(file.text(), text);
}

/// The layout `save` writes, with a name that has to be quoted.
#[test]
fn a_file_the_app_wrote_is_sealed_in_place_too() {
    let store: Store = toml::from_str(&LEGACY.replace("[pg", "[\"my.pg\"")).unwrap();
    let old = toml::to_string_pretty(&store).unwrap();
    for old in [old.replace('\n', "\r\n"), old] {
        let file = File::new("written", &old);
        assert_eq!(file.load(&FakeSealer::new()), (store.clone(), None));
        assert!(!file.text().contains(MARK));
        assert_eq!(file.load(&FakeSealer::new()), (store.clone(), None));
    }
}

#[test]
fn an_old_file_that_cannot_be_sealed_still_works_and_is_left_alone() {
    let file = File::new("no-store", LEGACY);
    let (mut store, unprotected) = file.load(&FakeSealer::unavailable());
    assert!(unprotected.unwrap().contains("not available"));
    assert_eq!(store, toml::from_str(LEGACY).unwrap());
    assert_eq!(file.text(), LEGACY);

    // Other connections can be deleted, renamed and added.
    store.remove("ms");
    let my = store.remove("my").unwrap();
    store.insert("renamed".into(), my);
    store.insert("open".into(), pg("postgres://h/db"));
    let unprotected = file.save(&store, &FakeSealer::unavailable()).unwrap();
    assert!(unprotected.is_some());
    assert_eq!(file.load(&FakeSealer::unavailable()).0, store);

    // But no new password gets in, and the file stays as it was.
    let before = file.text();
    store.insert("new".into(), pg("postgres://u:n3w@h/db"));
    let error = file.save(&store, &FakeSealer::unavailable()).unwrap_err();
    assert!(error.to_string().contains("nothing was saved"), "{error}");
    assert!(!error.to_string().contains("n3w"), "{error}");
    assert_eq!(file.text(), before);

    // Once sealing works, the next load catches up.
    store.remove("new");
    assert_eq!(file.load(&FakeSealer::new()), (store, None));
    assert!(!file.text().contains(MARK));
}

#[cfg(unix)]
#[test]
fn an_old_file_in_a_read_only_directory_still_works() {
    use std::os::unix::fs::PermissionsExt;
    let file = File::new("read-only-dir", LEGACY);
    let dir = file.0.parent().unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
    // Root is not stopped by this.
    if fs::write(dir.join("probe"), "").is_err() {
        let (store, unprotected) = file.load(&FakeSealer::new());
        assert!(unprotected.unwrap().contains("can't be rewritten"));
        assert_eq!(store, toml::from_str(LEGACY).unwrap());
        assert_eq!(file.text(), LEGACY);
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
}

// -- Saving ------------------------------------------------------------------

#[test]
fn unchanged_secrets_keep_their_tokens() {
    let file = File::new("churn", LEGACY);
    let sealer = FakeSealer::new();
    let (mut store, _) = file.load(&sealer);
    file.save(&store, &sealer).unwrap();
    let text = file.text();
    file.save(&store, &sealer).unwrap();
    assert_eq!(file.text(), text);

    // Not even a rename needs a new one, nor a change next to the password.
    let my = store.remove("my").unwrap();
    store.insert("renamed".into(), my);
    let host = url(&store["pg"]).replace("@h:", "@other:");
    store.get_mut("pg").unwrap().profile = Connection::Postgres { url: host };
    file.save(&store, &sealer).unwrap();
    let count = |text: &str| -> Vec<String> {
        let mut tokens: Vec<_> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
            .filter(|s| is_sealed(s))
            .map(String::from)
            .collect();
        tokens.sort();
        tokens
    };
    assert_eq!(count(&file.text()), count(&text));
    assert_eq!(file.load(&sealer).0, store);

    // A copy gets its own, so the file does not show that they are the same.
    let copy = store["renamed"].clone();
    store.insert("copy".into(), copy);
    file.save(&store, &sealer).unwrap();
    let mut tokens = count(&file.text());
    tokens.dedup();
    assert_eq!(tokens.len(), count(&text).len() + 1);
}

#[tokio::test]
async fn a_typed_password_is_sealed_even_if_it_looks_like_a_token() {
    let file = File::new("look-alike", "");
    let sealer = FakeSealer::new();
    let typed = FakeSealer::with_key([1; 32]).seal("x").unwrap();
    let store = Store::from([("a".into(), pg(&format!("postgres://u:{typed}@h/db")))]);
    file.save(&store, &sealer).unwrap();
    assert!(!file.text().contains(&typed));
    let (back, _) = file.load(&sealer);
    assert_eq!(back, store);
    assert!(check_readable(&back["a"]).is_ok());
}

// -- Secrets that cannot be opened -------------------------------------------

/// The file of another computer: `LEGACY`, sealed with another key.
fn foreign(test: &str) -> File {
    let file = File::new(test, LEGACY);
    file.load(&FakeSealer::with_key([9; 32]));
    file
}

#[tokio::test]
async fn what_cannot_be_opened_is_kept_and_never_used() {
    let file = foreign("foreign");
    let sealer = FakeSealer::new();
    let before: Store = toml::from_str(&file.text()).unwrap();
    let (mut store, unprotected) = file.load(&sealer);
    assert_eq!(unprotected, None);
    assert_eq!(store, before);
    for name in ["d1", "ms", "my", "pg"] {
        let error = connect_error(&store[name]).await;
        assert!(error.contains("enter it again"), "{name}: {error}");
        assert!(!error.contains("sealed.v1"), "{name}: {error}");
    }

    // Everything else can be changed, and the tokens survive.
    store.get_mut("pg").unwrap().group = None;
    store.remove("d1");
    file.save(&store, &sealer).unwrap();
    assert_eq!(toml::from_str::<Store>(&file.text()).unwrap(), store);

    // Enter it again.
    let new = url(&store["my"]).split_once('@').unwrap().1.to_string();
    store.insert("my".into(), pg(&format!("mysql://root:n3w@{new}")));
    file.save(&store, &sealer).unwrap();
    assert!(!file.text().contains("n3w"));
    assert!(check_readable(&file.load(&sealer).0["my"]).is_ok());
}

#[tokio::test]
async fn an_unreadable_hop_password_alone_stops_the_connection() {
    let file = foreign("foreign-hop");
    let (mut store, _) = file.load(&FakeSealer::new());
    let saved = store.get_mut("pg").unwrap();
    saved.profile = Connection::Postgres {
        url: "postgres://u:p@h/db".into(),
    };
    assert!(connect_error(saved).await.contains("enter it again"));
}

#[tokio::test]
async fn a_locked_store_is_told_from_a_foreign_file() {
    let file = File::new("locked", LEGACY);
    let sealer = FakeSealer::new();
    file.load(&sealer);
    let text = file.text();

    sealer.fail_open(true);
    let (store, _) = file.load(&sealer);
    let error = connect_error(&store["pg"]).await;
    assert!(error.contains("right now"), "{error}");
    assert!(error.contains("made to fail by a test"), "{error}");
    file.save(&store, &sealer).unwrap();
    assert_eq!(
        toml::from_str::<Store>(&file.text()).unwrap(),
        toml::from_str::<Store>(&text).unwrap()
    );

    // Unlocked: nothing was lost.
    sealer.fail_open(false);
    assert_eq!(file.load(&sealer).0, toml::from_str(LEGACY).unwrap());
}

/// A token next to something else is neither a token nor a password.
#[tokio::test]
async fn a_damaged_token_is_kept_and_never_used() {
    let token = FakeSealer::new().seal(MARK).unwrap();
    for password in [format!("{token}%21"), format!("x,{token}")] {
        let text = format!("[a]\ntype = \"postgres\"\nurl = \"postgres://u:{password}@h/db\"\n");
        let file = File::new("damaged", &text);
        let (store, _) = file.load(&FakeSealer::new());
        assert!(connect_error(&store["a"]).await.contains("enter it again"));
        file.save(&store, &FakeSealer::new()).unwrap();
        assert_eq!(file.text(), text);
        // Nor once a form has taken it apart and put it together again.
        let parts = split_sql_url(url(&store["a"])).unwrap();
        assert!(is_unreadable(&parts.password));
    }
}

/// The user put something next to a token that is still in the string.
#[test]
fn a_string_with_an_unreadable_token_inside_is_not_saved() {
    let file = foreign("mixed");
    let sealer = FakeSealer::new();
    let (mut store, _) = file.load(&sealer);
    let before = file.text();
    let quoted = url(&store["ms"]).replace("Password=", "Password='");
    let profile = Connection::Sqlserver { url: quoted };
    store.get_mut("ms").unwrap().profile = profile;
    let error = file.save(&store, &sealer).unwrap_err().to_string();
    assert!(error.contains("enter it again"), "{error}");
    assert_eq!(file.text(), before);
}

// -- Nothing leaks -----------------------------------------------------------

#[test]
fn nothing_shown_holds_a_secret_or_a_token() {
    let file = foreign("shown");
    let (tokens, _) = file.load(&FakeSealer::new());
    let (secrets, _) = file.load(&FakeSealer::with_key([9; 32]));
    let mut awkward = secrets.clone();
    for (name, bad) in [("a", "postgres://u:S3/CRET@h"), ("b", "h password S3CRET")] {
        awkward.insert(name.into(), pg(bad));
    }
    for store in [tokens, secrets, awkward] {
        for saved in store.values() {
            let shown = format!("{} {saved:?} {saved:#?}", saved.summary());
            assert!(!shown.contains(MARK), "{shown}");
            assert!(!shown.contains("CRET"), "{shown}");
            assert!(!shown.contains("sealed.v1"), "{shown}");
        }
    }
    let parts = split_sql_url("postgres://u:S3CRET@h/db").unwrap();
    assert!(!format!("{parts:?}").contains(MARK));
}

#[test]
fn a_file_that_does_not_parse_is_not_quoted_nor_overwritten() {
    for bad in [
        "[a]\ntype = \"postgres\"\nurl = \"postgres://u:S3CRET@h/db",
        "[a]\ntype = \"d1\"\naccount_id = \"a\"\ndatabase_id = \"d\"\napi_token = [\"S3CRET\"]\n",
        "[a]\ntype = \"postgres\"\nurl = \"postgres://h\"\nsql_files = \"S3CRET\"\n",
    ] {
        let file = File::new("bad", bad);
        let error = load_from(&file.0, &FakeSealer::new()).unwrap_err();
        assert!(!error.to_string().contains(MARK), "{error}");
        assert!(file.save(&Store::new(), &FakeSealer::new()).is_err());
        assert_eq!(file.text(), bad);
    }
}

#[test]
fn an_unreadable_password_is_masked_in_an_ado_string_for_editing() {
    let file = foreign("mask");
    let (store, _) = file.load(&FakeSealer::new());
    let url = url(&store["ms"]);
    let (shown, token) = mask_unreadable_ado(url, "***").unwrap();
    assert_eq!(
        shown,
        "Server=tcp:h,1433;Database=d;User Id=sa;Password=***;Encrypt=true"
    );
    assert_eq!(shown.replace("***", &token), url);
    let twice = format!("{url};Pwd={token}");
    assert_eq!(
        mask_unreadable_ado(&twice, "***"),
        Some(("***".into(), twice.clone()))
    );
    assert_eq!(mask_unreadable_ado("Server=h;Password=p", "***"), None);
}
