#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod config;
mod discovery;
mod files;
mod icon;
mod input;
mod layout;
mod monitors;
mod net;
mod pairing;
mod platform;
mod proto;
mod state;
mod tray;
mod update;
mod ui;

use crate::config::{Config, Edge, Role};
use crate::state::{AppCmd, Shared};
use anyhow::{Context, Result};
use crossbeam_channel::bounded;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    if let Err(err) = run() {
        platform::error_box(&format!("InSwitch could not start.\n\n{err:#}"));
    }
}

fn run() -> Result<()> {
    platform::set_dpi_aware();
    platform::disable_background_throttling();

    let args = Args::parse()?;
    if args.help {
        print_help();
        return Ok(());
    }

    let config_path = args.config.clone().unwrap_or_else(Config::path);
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let migrated = args.config.is_none() && platform::migrate_old_name(&config_path);
    let mut config = Config::load_or_create(&config_path)?;
    args.apply(&mut config)?;
    config.normalise();
    config.save(&config_path)?;

    // Run as administrator: start again elevated, unless this already is
    // that restart (then Windows' consent was given or refused).
    if config.run_as_admin
        && !platform::is_elevated()
        && !args.after_restart
        && !args.allow_multiple
    {
        if platform::relaunch_as_admin() {
            return Ok(());
        }
    }

    let _guard = if args.allow_multiple {
        None
    } else {
        let mut guard = platform::single_instance();
        if args.after_restart {
            // The copy that restarted us may still be closing.
            for _ in 0..50 {
                if guard.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
                guard = platform::single_instance();
            }
        }
        if guard.is_none() {
            platform::already_running_notice();
            return Ok(());
        }
        guard
    };

    let (cmd_tx, cmd_rx) = bounded::<AppCmd>(64);
    let (clip_tx, clip_rx) = bounded::<clipboard::ClipboardCmd>(16);
    let shared = Arc::new(Shared::new(
        config.clone(),
        config_path.clone(),
        clip_tx,
        cmd_tx,
    ));

    shared.log("InSwitch starting");
    shared.log(format!("Config: {}", config_path.display()));
    if migrated {
        shared.log("Settings copied from InputSwitch (the app's previous name)");
    }
    if config.start_with_windows && !args.allow_multiple {
        platform::refresh_autostart(config.run_as_admin);
    }
    shared.log(if platform::is_elevated() {
        "Running as administrator"
    } else {
        "Running without administrator rights; apps that run as administrator cannot be controlled"
    });
    shared.log(format!(
        "Role: {} | port: {} | edge: {}",
        config.role,
        config.listen_port,
        config.edge.label()
    ));

    shared.enabled.store(config.start_connected, Ordering::SeqCst);
    if config.hide_cursor_away {
        // Undo a hidden pointer left behind if InSwitch did not exit cleanly.
        platform::restore_cursors();
    }
    input::start(shared.clone());
    clipboard::start(shared.clone(), clip_rx);
    discovery::start(shared.clone());
    files::init(shared.clone());
    update::start(shared.clone());
    pairing::start_server(shared.clone());

    let net_shared = shared.clone();
    std::thread::spawn(move || net::supervisor(net_shared, cmd_rx));

    tray::start(shared.clone());

    let start_visible = !args.tray && !config.start_minimized;
    let ui_result = ui::run(shared.clone(), start_visible);

    shared.exit.store(true, Ordering::SeqCst);
    shared.enabled.store(false, Ordering::SeqCst);
    let _ = shared.cmd_tx.try_send(AppCmd::Exit);
    input::shutdown();
    tray::stop();
    std::thread::sleep(Duration::from_millis(250));
    shared.log("InSwitch stopped");

    ui_result.map_err(|err| anyhow::anyhow!("{err}"))
}

/// Ends the process if the normal shutdown has not finished in time. A
/// hidden or minimised settings window may never process its close request,
/// which used to leave InSwitch running after Exit.
pub fn force_exit_after(delay: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        input::shutdown();
        input::inject_release_all();
        std::process::exit(0);
    });
}

struct Args {
    help: bool,
    tray: bool,
    allow_multiple: bool,
    after_restart: bool,
    config: Option<PathBuf>,
    role: Option<Role>,
    peer: Option<String>,
    port: Option<u16>,
    code: Option<String>,
    edge: Option<Edge>,
}

impl Args {
    fn parse() -> Result<Self> {
        let mut args = Self {
            help: false,
            tray: false,
            allow_multiple: false,
            after_restart: false,
            config: None,
            role: None,
            peer: None,
            port: None,
            code: None,
            edge: None,
        };
        let mut iter = std::env::args().skip(1);
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--help" | "-h" => args.help = true,
                "--tray" | "--minimized" => args.tray = true,
                "--allow-multiple" => args.allow_multiple = true,
                "--after-restart" => args.after_restart = true,
                "--config" => {
                    args.config = Some(PathBuf::from(iter.next().context("--config needs a path")?))
                }
                "--master" => args.role = Some(Role::Master),
                "--slave" => {
                    args.role = Some(Role::Slave);
                    args.peer = Some(iter.next().context("--slave needs the master address")?)
                }
                "--port" => {
                    args.port = Some(
                        iter.next()
                            .context("--port needs a number")?
                            .parse()
                            .context("invalid port")?,
                    )
                }
                "--code" => args.code = Some(iter.next().context("--code needs a value")?),
                "--edge" => {
                    let value = iter.next().context("--edge needs left/right/top/bottom")?;
                    args.edge = Some(match value.to_ascii_lowercase().as_str() {
                        "left" => Edge::Left,
                        "right" => Edge::Right,
                        "top" => Edge::Top,
                        "bottom" => Edge::Bottom,
                        _ => anyhow::bail!("invalid edge: {value}"),
                    });
                }
                other => anyhow::bail!("unknown argument: {other}\nUse --help for usage."),
            }
        }
        Ok(args)
    }

    fn apply(&self, config: &mut Config) -> Result<()> {
        if let Some(role) = self.role {
            config.role = role;
        }
        if let Some(peer) = &self.peer {
            config.peer = peer.clone();
        }
        if let Some(port) = self.port {
            config.listen_port = port;
        }
        if let Some(code) = &self.code {
            config.pairing_code = code.clone();
        }
        if let Some(edge) = self.edge {
            config.edge = edge;
        }
        config.normalise();
        config.validate()?;
        Ok(())
    }
}

const HELP: &str = "InSwitch — encrypted keyboard/mouse/clipboard sharing for Windows

Usage: InSwitch [options]

Options:
  --tray                  Start minimised to the system tray
  --config <path>         Use a specific config file (testing)
  --allow-multiple        Allow more than one instance (testing)
  --master                Run as master (keyboard/mouse attached)
  --slave <host[:port]>   Run as slave, connecting to the master
  --port <port>           Listening port (default 45873)
  --code <value>          Pairing code (both PCs must match)
  --edge <side>           Master edge: left, right, top, bottom
  -h, --help              Show this help

Emergency release while controlling another PC: Ctrl+Alt+Esc
Settings are stored in %APPDATA%\\InSwitch\\config.toml";

fn print_help() {
    if cfg!(debug_assertions) {
        println!("{HELP}");
    } else {
        platform::info_box(HELP);
    }
}
