//! The private PostgreSQL server of this program. Only this computer can reach it, and only with generated passwords.

use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use sqlx::{Connection, PgConnection};

use crate::Secrets;

pub struct Postgres {
    bin: PathBuf,
    data: PathBuf,
    log: PathBuf,
    port: u16,
}

fn free_port() -> Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

impl Postgres {
    pub fn new(app: &Path, data: &Path, logs: &Path) -> Result<Self> {
        Ok(Self {
            bin: app.join("pgsql/bin"),
            data: data.join("pg"),
            log: logs.join("database.log"),
            port: free_port()?,
        })
    }

    fn command(&self, tool: &str) -> Command {
        let mut c = Command::new(self.bin.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)));
        // The server inherits these. A pipe would never close, and with a console Ctrl+C would reach it too.
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
        c
    }

    /// Creates the database files on the first start.
    pub fn create(&self, secrets: &Secrets) -> Result<()> {
        if self.data.exists() {
            return Ok(());
        }
        let partial = self.data.with_extension("partial");
        if partial.exists() {
            fs::remove_dir_all(&partial)?;
        }
        let password = self.data.with_extension("password");
        fs::write(&password, &secrets.postgres_password)?;
        let log = fs::File::create(&self.log)?;
        let done = self
            .command("initdb")
            .stdout(log.try_clone()?)
            .stderr(log)
            .arg("-D")
            .arg(&partial)
            .arg("--pwfile")
            .arg(&password)
            .args(["--username=postgres", "--auth=scram-sha-256", "--encoding=UTF8", "--locale=C"])
            .args(["--locale-provider=icu", "--icu-locale=en"])
            .status();
        fs::remove_file(&password)?;
        ensure!(
            done.context("initdb")?.success(),
            "the database could not be created, see {}",
            self.log.display()
        );
        crate::rename(&partial, &self.data)
    }

    pub fn is_running(&self) -> Result<bool> {
        if !self.data.exists()
            || !self.command("pg_ctl").arg("status").arg("-D").arg(&self.data).status()?.success()
        {
            return Ok(false);
        }
        // Off Windows, pg_ctl only looks whether a process has that number, and stopping signals it. Ours answers.
        let pid = fs::read_to_string(self.data.join("postmaster.pid")).unwrap_or_default();
        let port = pid.lines().nth(3).and_then(|p| p.trim().parse::<u16>().ok()).unwrap_or_default();
        for _ in 0..40 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Ok(true);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        bail!("the database did not end properly. Restart the computer")
    }

    pub fn start(&self) -> Result<()> {
        // It only writes a few lines per start.
        let _ = fs::remove_file(&self.log);
        let mut options = format!("-p {} -c listen_addresses=127.0.0.1", self.port);
        if cfg!(unix) {
            options.push_str(" -c unix_socket_directories=''");
        }
        let done = self
            .command("pg_ctl")
            .args(["start", "-w", "-t", "120", "-o", &options, "-D"])
            .arg(&self.data)
            .arg("-l")
            .arg(&self.log)
            .status()
            .context("pg_ctl")?;
        ensure!(done.success(), "the database did not start, see {}", self.log.display());
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        let done =
            self.command("pg_ctl").args(["stop", "-w", "-m", "fast", "-D"]).arg(&self.data).status()?;
        ensure!(done.success(), "the database did not stop, see {}", self.log.display());
        Ok(())
    }

    /// The passwords are hexadecimal, so they need no escaping.
    fn url(&self, role: &str, password: &str, database: &str) -> String {
        format!("postgres://{role}:{password}@127.0.0.1:{}/{database}", self.port)
    }

    /// The application's own role: not a superuser, or row level security would not apply.
    pub async fn prepare(&self, secrets: &Secrets) -> Result<String> {
        let mut admin =
            PgConnection::connect(&self.url("postgres", &secrets.postgres_password, "postgres")).await?;
        let found: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_roles WHERE rolname = 'businessos')")
                .fetch_one(&mut admin)
                .await?;
        if !found {
            let create = format!(
                "CREATE ROLE businessos LOGIN NOSUPERUSER NOBYPASSRLS PASSWORD '{}'",
                secrets.app_password
            );
            sqlx::query(sqlx::AssertSqlSafe(create)).execute(&mut admin).await?;
        }
        let found: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_database WHERE datname = 'businessos')")
                .fetch_one(&mut admin)
                .await?;
        if !found {
            sqlx::query("CREATE DATABASE businessos OWNER businessos").execute(&mut admin).await?;
        }
        admin.close().await?;
        Ok(self.url("businessos", &secrets.app_password, "businessos"))
    }

    pub async fn has_business(&self, secrets: &Secrets) -> Result<bool> {
        let url = self.url("postgres", &secrets.postgres_password, "businessos");
        let mut admin = PgConnection::connect(&url).await?;
        let found =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM organizations)").fetch_one(&mut admin).await?;
        admin.close().await?;
        Ok(found)
    }
}
