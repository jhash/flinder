use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};
use flinder_engine::Config;
use flinder_store::Store;

use crate::render;
use crate::schedule::{Agent, CHECK};

const RECENT_RUNS: i64 = 5;
const UNLOAD_POLLS: u32 = 50;
const UNLOAD_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);
const STATUS_KEYS: [&str; 5] = [
    "state =",
    "pid =",
    "runs =",
    "last exit code =",
    "run interval =",
];

pub fn install(agent: &Agent) -> Result<()> {
    let binary = std::env::current_exe()?.canonicalize()?;
    let home = Config::home_dir();
    std::fs::create_dir_all(home.join("logs"))?;
    let home = home.canonicalize()?;
    let path = agent.plist_path(&user_home()?);
    std::fs::create_dir_all(path.parent().context("plist path has no parent")?)?;
    let search_path = std::env::var("PATH").unwrap_or_default();
    std::fs::write(&path, agent.plist(&binary, &home, &search_path))?;
    let uid = uid()?;
    if is_loaded(agent, uid)? {
        launchctl(&agent.bootout_args(uid))?;
        wait_until_unloaded(agent, uid)?;
    }
    launchctl(&agent.bootstrap_args(uid, &path))?;
    println!("Installed {}", path.display());
    println!("Binary {}", binary.display());
    Ok(())
}

pub fn uninstall(agent: &Agent) -> Result<()> {
    let uid = uid()?;
    if is_loaded(agent, uid)? {
        launchctl(&agent.bootout_args(uid))?;
    }
    let path = agent.plist_path(&user_home()?);
    match std::fs::remove_file(&path) {
        Ok(()) => println!("Removed {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("Not installed"),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

pub fn restart(agent: &Agent) -> Result<()> {
    let uid = uid()?;
    if !is_loaded(agent, uid)? {
        bail!(
            "{} is not installed; run its install command first",
            agent.label
        );
    }
    launchctl(&agent.kickstart_args(uid))?;
    println!("Restarted {}", agent.label);
    Ok(())
}

pub async fn status(store: &Store) -> Result<()> {
    print_agent(&CHECK)?;
    print_recent_runs(store).await
}

pub fn print_agent(agent: &Agent) -> Result<()> {
    let uid = uid()?;
    let path = agent.plist_path(&user_home()?);
    println!("Plist: {} ({})", path.display(), exists_text(&path));
    let output = run_launchctl(&agent.print_args(uid))?;
    if output.status.success() {
        println!("Loaded: yes");
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines().map(str::trim) {
            if STATUS_KEYS.iter().any(|key| line.starts_with(key)) {
                println!("  {line}");
            }
        }
    } else {
        println!("Loaded: no");
    }
    Ok(())
}

async fn print_recent_runs(store: &Store) -> Result<()> {
    let runs = store.recent_runs(RECENT_RUNS).await?;
    if runs.is_empty() {
        println!("\nNo runs yet.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = runs
        .iter()
        .map(|run| {
            vec![
                run.id.to_string(),
                run.slot_date.to_string(),
                run.slot.clone(),
                run.status.clone(),
                run.detail.clone().unwrap_or_default(),
            ]
        })
        .collect();
    println!(
        "\nRecent runs:\n{}",
        render::table(&["id", "date", "slot", "status", "detail"], &rows)
    );
    Ok(())
}

fn exists_text(path: &Path) -> &'static str {
    if path.exists() { "present" } else { "missing" }
}

fn user_home() -> Result<PathBuf> {
    std::env::home_dir().context("cannot determine home directory")
}

fn uid() -> Result<u32> {
    let output = Command::new("id").arg("-u").output()?;
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .context("could not read user id")
}

fn wait_until_unloaded(agent: &Agent, uid: u32) -> Result<()> {
    for _ in 0..UNLOAD_POLLS {
        if !is_loaded(agent, uid)? {
            return Ok(());
        }
        std::thread::sleep(UNLOAD_POLL_INTERVAL);
    }
    bail!("{} did not unload within 10 seconds", agent.label)
}

fn is_loaded(agent: &Agent, uid: u32) -> Result<bool> {
    Ok(run_launchctl(&agent.print_args(uid))?.status.success())
}

fn run_launchctl(args: &[String]) -> Result<Output> {
    Ok(Command::new("launchctl").args(args).output()?)
}

fn launchctl(args: &[String]) -> Result<()> {
    let output = run_launchctl(args)?;
    if !output.status.success() {
        bail!(
            "launchctl {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}
