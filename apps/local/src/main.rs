//! BusinessOS on one computer: starts its own database and server, and opens the browser.
//! `BusinessOS`, `BusinessOS backup`, `BusinessOS restore <file>`

#![forbid(unsafe_code)]

mod backup;
mod postgres;
mod web;

use std::{
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use businessos_server::{AppState, app, config::Config, db};
use postgres::Postgres;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.tar.gz"));
const PORTS: std::ops::Range<u16> = 8765..8775;

#[derive(Serialize, Deserialize)]
pub struct Secrets {
    postgres_password: String,
    app_password: String,
    jwt_secret: String,
}

/// Virus scanners hold new files open for a moment.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    for _ in 0..40 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    fs::rename(from, to).with_context(|| format!("moving {} to {}", from.display(), to.display()))
}

fn home() -> Result<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("BUSINESSOS_HOME") {
        return Ok(std::path::absolute(dir)?);
    }
    let local = if cfg!(windows) { var("LOCALAPPDATA") } else { var("HOME").map(|h| h.join(".local/share")) };
    Ok(local.context("no folder for application data")?.join("BusinessOS"))
}

/// PostgreSQL's tools cannot read a path with letters outside the PC's own code page, such as a user name in Gujarati.
/// Windows has a second, plain name for such a folder.
fn plain(dir: PathBuf) -> Result<PathBuf> {
    if !cfg!(windows) || dir.to_string_lossy().is_ascii() {
        return Ok(dir);
    }
    let mut c = Command::new("cmd");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(
        &mut c,
        r#"/d /v:on /c for %I in ("!BUSINESSOS_FOLDER!") do @echo %~sI"#,
    );
    let out = c.env("BUSINESSOS_FOLDER", &dir).output()?;
    let short = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    ensure!(
        short.to_string_lossy().is_ascii() && short.is_dir(),
        "the database cannot work in {}. Create a folder with an English name, for example C:\\BusinessOS, and set the \
         environment variable BUSINESSOS_HOME to it",
        dir.display()
    );
    Ok(short)
}

/// The names and sizes of all files, to notice a folder that is not complete.
fn contents(dir: &Path) -> Result<String> {
    fn add(dir: &Path, prefix: &str, to: &mut Vec<String>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                add(&entry.path(), &name, to)?;
            } else if name != "/contents.txt" {
                to.push(format!("{} {name}\n", entry.metadata()?.len()));
            }
        }
        Ok(())
    }
    let mut all = vec![];
    add(dir, "", &mut all)?;
    all.sort();
    Ok(all.concat())
}

/// Unpacks this version's programs once and removes those of earlier versions.
fn unpack(home: &Path) -> Result<PathBuf> {
    ensure!(
        !PAYLOAD.is_empty(),
        "this copy was built without PostgreSQL and the web app; see apps/local/README.md"
    );
    let id: String = Sha256::digest(PAYLOAD)[..6].iter().map(|b| format!("{b:02x}")).collect();
    let dir = home.join(format!("app-{id}"));
    let complete =
        |dir: &Path| Some(fs::read_to_string(dir.join("contents.txt")).ok()? == contents(dir).ok()?);
    if complete(&dir) != Some(true) {
        println!("Preparing the first start of this version ...");
        if dir.exists() {
            fs::remove_dir_all(&dir).context("replacing incomplete program files; restart the computer")?;
        }
        let partial = home.join("app.partial");
        if partial.exists() {
            fs::remove_dir_all(&partial)?;
        }
        tar::Archive::new(flate2::read::GzDecoder::new(PAYLOAD)).unpack(&partial)?;
        fs::write(partial.join("contents.txt"), contents(&partial)?)?;
        backup::sync(&partial)?;
        rename(&partial, &dir)?;
    }
    for entry in fs::read_dir(home)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with("app-") && entry.path() != dir {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(dir)
}

fn secrets(data: &Path) -> Result<Secrets> {
    let file = data.join("secrets.json");
    if file.exists() {
        return serde_json::from_slice(&fs::read(&file)?)
            .with_context(|| format!("{} is damaged", file.display()));
    }
    ensure!(!data.join("pg").exists(), "{} is missing; restore a backup", file.display());
    let new = || rand::random::<[u8; 32]>().iter().map(|b| format!("{b:02x}")).collect();
    let made = Secrets { postgres_password: new(), app_password: new(), jwt_secret: new() };
    // The folder belongs to this user alone on Windows; elsewhere we have to say so.
    #[cfg(unix)]
    fs::set_permissions(data, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let partial = data.join("secrets.partial");
    let mut out = File::create(&partial)?;
    out.write_all(&serde_json::to_vec_pretty(&made)?)?;
    out.sync_all()?;
    rename(&partial, &file)?;
    Ok(made)
}

fn open_browser(url: &str) {
    if std::env::var_os("BUSINESSOS_NO_BROWSER").is_some() {
        return;
    }
    let mut c = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    // The address is on the screen as well.
    let _ = c.arg(url).spawn();
}

async fn listen() -> Result<TcpListener> {
    for port in PORTS {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", port)).await {
            return Ok(l);
        }
    }
    bail!("ports {} to {} are all in use", PORTS.start, PORTS.end - 1)
}

#[cfg(windows)]
async fn closed() -> Result<()> {
    use tokio::signal::windows as w;
    let (mut c, mut b) = (w::ctrl_c()?, w::ctrl_break()?);
    let (mut close, mut logoff, mut shutdown) = (w::ctrl_close()?, w::ctrl_logoff()?, w::ctrl_shutdown()?);
    tokio::select! {
        _ = c.recv() => {} _ = b.recv() => {} _ = close.recv() => {} _ = logoff.recv() => {} _ = shutdown.recv() => {}
    }
    Ok(())
}
#[cfg(unix)]
async fn closed() -> Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let (mut term, mut hup) = (signal(SignalKind::terminate())?, signal(SignalKind::hangup())?);
    tokio::select! { r = tokio::signal::ctrl_c() => r?, _ = term.recv() => {}, _ = hup.recv() => {} }
    Ok(())
}

fn newest_migration() -> String {
    db::MIGRATOR.iter().map(|m| m.version).max().unwrap_or_default().to_string()
}

async fn serve(home: &Path, app_dir: &Path, postgres: &Postgres, secrets: Secrets) -> Result<()> {
    let database_url = postgres.prepare(&secrets).await?;
    let database = db::Db::connect(&database_url, 10).await?;
    db::MIGRATOR.run(database.pool()).await.context("updating the database")?;
    database.ensure_rls_applies().await?;
    fs::write(home.join("data/version.txt"), newest_migration())?;
    let config = Config {
        database_url,
        bind: String::new(),
        jwt_secret: secrets.jwt_secret.clone(),
        allowed_origins: vec![],
        secure_cookies: false,
        // Until the first business exists. Only this computer can reach the program.
        allow_signup: !postgres.has_business(&secrets).await?,
        trust_proxy: false,
        db_max_connections: 10,
    };
    let first = config.allow_signup;
    let router = web::router(app(AppState::new(database, config)), &app_dir.join("web"), first);
    let listener = listen().await?;
    let url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let entry = if first { format!("{url}/register") } else { url.clone() };
    fs::write(home.join("address.txt"), &url)?;
    println!(
        "\n  BusinessOS is running:  {url}\n\n  Keep this window open while you work. Close it to stop.\n"
    );
    open_browser(&entry);
    let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>());
    tokio::select! { r = server => r?, r = closed() => r? }
    println!("Stopping ...");
    Ok(())
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let home = home()?;
    fs::create_dir_all(&home)?;
    let home = plain(home)?;
    let (data, backups, logs) = (home.join("data"), home.join("backups"), home.join("logs"));
    for dir in [&backups, &logs] {
        fs::create_dir_all(dir)?;
    }
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(home.join("lock"))?;
    if lock.try_lock().is_err() {
        ensure!(command.is_empty(), "BusinessOS is running. Close its window first.");
        let url = fs::read_to_string(home.join("address.txt")).unwrap_or_default();
        ensure!(!url.is_empty(), "BusinessOS is just starting in another window.");
        println!("BusinessOS is already running: {url}");
        open_browser(&url);
        return Ok(());
    }
    let _ = fs::remove_file(home.join("address.txt"));

    if command != "restore" {
        backup::recover(&data)?;
    }
    let app_dir = unpack(&home)?;
    let postgres = Postgres::new(&app_dir, &data, &logs)?;
    // Left over when this program was killed.
    if postgres.is_running()? {
        postgres.stop()?;
    }
    match command.as_str() {
        "" => {}
        "backup" => {
            println!("Backup: {}", backup::create(&data, &backups)?.display());
            return Ok(());
        }
        "restore" => {
            let file = PathBuf::from(args.next().context("name the backup file")?);
            if let Some(old) = backup::restore(&file, &data)? {
                println!("The data from before is kept in {}", old.display());
            }
            println!("Restored {}. Start BusinessOS again.", file.display());
            return Ok(());
        }
        other => bail!("unknown command {other:?}; use backup or restore <file>"),
    }

    println!("BusinessOS is starting ...");
    // What the database was last updated to. There is no way back from an update but a backup.
    let version_file = data.join("version.txt");
    let version = newest_migration();
    if data.join("pg").exists() {
        if fs::read_to_string(&version_file).ok().as_deref() != Some(&version) {
            let made = backup::create(&data, &backups).context("the backup before the update failed")?;
            println!("Backup before the update: {}", made.display());
        } else if backup::due(&backups)? {
            match backup::create(&data, &backups) {
                Ok(made) => println!("Daily backup: {}", made.display()),
                Err(e) => eprintln!("\n  WARNING: TODAY'S BACKUP FAILED: {e:#}\n  Is the disk full?\n"),
            }
        }
    }
    fs::create_dir_all(&data)?;
    let secrets = secrets(&data)?;
    postgres.create(&secrets)?;
    postgres.start()?;
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(serve(&home, &app_dir, &postgres, secrets));
    // Windows gives a closing window five seconds.
    runtime.shutdown_timeout(Duration::from_secs(1));
    let stopped = postgres.stop();
    let _ = fs::remove_file(home.join("address.txt"));
    result.and(stopped)
}

fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let command = std::env::args_os().len() > 1;
    let result = run();
    if let Err(e) = &result {
        eprintln!("\nBusinessOS stopped: {e:#}");
    }
    // A double click closes the window at the end, before anyone could read this.
    if (command || result.is_err()) && std::io::stdin().is_terminal() {
        println!("\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
