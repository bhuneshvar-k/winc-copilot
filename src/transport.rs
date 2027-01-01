//! Each pipe has one reader. All protocol state belongs to the main event loop.
//! A stalled server must not hold up Winc selection events or shutdown.
use crate::config::Config;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufReader, BufWriter},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};
use winc_plugin::wire;

pub enum Event {
    Host(Value),
    Server(u64, Value),
    Disconnected(u64),
    NpmPrefix(Option<PathBuf>),
    Exit,
}

pub fn read_host(tx: SyncSender<Event>) {
    let mut input = BufReader::new(io::stdin().lock());
    while let Some(v) = wire::read(&mut input) {
        if tx.send(Event::Host(v)).is_err() {
            return;
        }
    }
    let _ = tx.send(Event::Exit);
}

pub fn write_host(msg: &Value) -> bool {
    wire::write(io::stdout().lock(), msg).is_ok()
}

const NODE: &str = if cfg!(windows) { "node.exe" } else { "node" };
const NPM: &str = if cfg!(windows) { "npm.cmd" } else { "npm" };
const ENTRY: &str = "node_modules/@github/copilot-language-server/dist/language-server.js";

fn executable(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(windows)]
    {
        ["exe", "cmd", "bat"]
            .iter()
            .any(|ext| has_extension(path, ext))
    }
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn on_path(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| executable(p))
}

fn configured(path: &Path) -> PathBuf {
    if let Ok(relative) = path.strip_prefix("~")
        && let Some(home) = env::home_dir()
    {
        return home.join(relative);
    }
    path.to_owned()
}

fn in_bin(dir: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &[
            "copilot-language-server.exe",
            "copilot-language-server.cmd",
            "copilot-language-server.bat",
        ]
    } else {
        &["copilot-language-server"]
    };
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|p| executable(p))
}

fn in_prefix(prefix: &Path) -> Option<PathBuf> {
    if !prefix.is_absolute() {
        return None;
    }
    let (bin, lib) = if cfg!(windows) {
        (prefix.to_owned(), prefix.to_owned())
    } else {
        (prefix.join("bin"), prefix.join("lib"))
    };
    in_bin(&bin).or_else(|| {
        let js = lib.join(ENTRY);
        js.is_file().then_some(js)
    })
}

#[cfg(unix)]
fn unix_fallback_dirs() -> Vec<PathBuf> {
    if env::var_os("WINC_DISABLE_SYSTEM_FALLBACK").is_some() {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    if let Some(home) = env::home_dir() {
        let nvm = home.join(".nvm/versions/node");
        if let Ok(entries) = std::fs::read_dir(&nvm) {
            let mut bins: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path().join("bin"))
                .filter(|p| p.is_dir())
                .collect();
            bins.sort();
            bins.reverse();
            dirs.extend(bins);
        }
        dirs.push(home.join(".local/bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

fn find_program(name: &str) -> Option<PathBuf> {
    if let Some(found) = on_path(name) {
        return Some(found);
    }
    #[cfg(unix)]
    {
        unix_fallback_dirs()
            .into_iter()
            .map(|dir| dir.join(name))
            .find(|p| executable(p))
    }
    #[cfg(not(unix))]
    None
}

fn discover(cfg: &Config, prefix: Option<&Path>) -> Option<PathBuf> {
    if !cfg.server.is_empty() {
        return Some(configured(Path::new(&cfg.server)));
    }
    if let Some(p) = env::var_os("WINC_COPILOT_SERVER").filter(|p| !p.is_empty()) {
        return Some(configured(Path::new(&p)));
    }
    if let Some(path) = env::var_os("PATH")
        && let Some(server) = env::split_paths(&path)
            .filter(|d| d.is_absolute())
            .find_map(|d| in_bin(&d))
    {
        return Some(server);
    }
    ["npm_config_prefix", "NPM_CONFIG_PREFIX"]
        .into_iter()
        .filter_map(env::var_os)
        .find_map(|p| in_prefix(Path::new(&p)))
        .or_else(|| prefix.and_then(in_prefix))
        .or_else(|| {
            #[cfg(windows)]
            {
                in_prefix(&PathBuf::from(env::var_os("APPDATA")?).join("npm"))
            }
            #[cfg(unix)]
            {
                unix_fallback_dirs()
                    .into_iter()
                    .find_map(|d| in_bin(&d))
                    .or_else(|| in_prefix(&env::home_dir()?.join(".local")))
            }
        })
}

// Query the user configuration once off the editor thread. Do not inherit a
// workspace cwd or look for an npm executable in the document directory.
pub fn query_prefix(tx: SyncSender<Event>) {
    thread::spawn(move || {
        let _ = tx.send(Event::NpmPrefix(npm_prefix()));
    });
}

fn npm_prefix() -> Option<PathBuf> {
    let mut cmd = Command::new(find_program(NPM)?);
    cmd.args(["prefix", "-g"])
        .current_dir(env::home_dir()?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    sanitize(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    let path = PathBuf::from(std::str::from_utf8(&output.stdout).ok()?.trim());
    path.is_absolute().then_some(path)
}

fn resolve_entry(path: PathBuf) -> PathBuf {
    // npm creates a .cmd shim on Windows and a symlink on Unix. Run
    // the JS entry directly, so nodePath and process shutdown work for both.
    if cfg!(windows)
        && (has_extension(&path, "cmd") || has_extension(&path, "bat"))
        && path
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("copilot-language-server"))
        && let Some(parent) = path.parent()
        && let js = parent.join(ENTRY)
        && js.is_file()
    {
        return js;
    }
    #[cfg(unix)]
    if path.is_symlink()
        && let Ok(target) = path.canonicalize()
        && javascript(&target)
    {
        return target;
    }
    path
}

fn javascript(path: &Path) -> bool {
    ["js", "cjs", "mjs"]
        .iter()
        .any(|ext| has_extension(path, ext))
}

fn launch(cfg: &Config, prefix: Option<&Path>) -> Result<(Command, PathBuf), &'static str> {
    let Some(path) = discover(cfg, prefix) else {
        return Err(
            if find_program(NPM).is_none() || find_program(NODE).is_none() {
                "CLS not found. Install Node.js LTS + npm (with PATH), then install via Required Programs or set serverPath"
            } else {
                "CLS not found. Open Settings → Plugins → Copilot → Required Programs → Install, or set serverPath"
            },
        );
    };
    if !path.is_absolute() || !path.is_file() {
        return Err(
            "Invalid server path; select the absolute path to the official CLS binary in serverPath",
        );
    }
    let path = resolve_entry(path);
    let mut cmd = if javascript(&path) {
        let node = if cfg.node.is_empty() {
            find_program(NODE)
                .or_else(|| {
                    let node = path.ancestors().nth(5)?.join(NODE);
                    (cfg!(windows) && executable(&node)).then_some(node)
                })
                .ok_or("Node.js not found; install Node.js LTS (in PATH) or configure nodePath")?
        } else {
            configured(Path::new(&cfg.node))
        };
        if !executable(&node) || (cfg!(windows) && !has_extension(&node, "exe")) {
            return Err(
                "Invalid Node.js path; select an executable node or node.exe absolute path",
            );
        }
        let mut cmd = Command::new(node);
        cmd.arg(&path);
        cmd
    } else if executable(&path) {
        Command::new(&path)
    } else {
        return Err("CLS is not executable; check serverPath and file permissions");
    };
    cmd.arg("--stdio")
        .current_dir(path.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    sanitize(&mut cmd);
    Ok((cmd, path))
}

fn sanitize(cmd: &mut Command) {
    // Use CLS's own device flow and credential management. Do not inspect
    // or forward editor/terminal overrides for personal access tokens.
    for name in [
        "GITHUB_TOKEN",
        "GH_TOKEN",
        "COPILOT_GITHUB_TOKEN",
        "GITHUB_COPILOT_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "NODE_OPTIONS",
        "NODE_PATH",
    ] {
        cmd.env_remove(name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
}

pub struct Server {
    child: Child,
    outbound: SyncSender<Value>,
    ack: Receiver<()>,
    pub path: PathBuf,
}

impl Server {
    pub fn start(
        cfg: &Config,
        prefix: Option<&Path>,
        generation: u64,
        tx: SyncSender<Event>,
    ) -> Result<Self, &'static str> {
        let (mut cmd, path) = launch(cfg, prefix)?;
        let mut child = cmd.spawn().map_err(
            |_| "Failed to start official language server; check file permissions and runtime",
        )?;
        let mut input = BufReader::new(child.stdout.take().unwrap());
        let mut output = BufWriter::new(child.stdin.take().unwrap());
        let (outbound, queue) = mpsc::sync_channel::<Value>(64);
        let (acknowledge, ack) = mpsc::channel();
        let fail = tx.clone();
        thread::spawn(move || {
            while let Ok(v) = queue.recv() {
                if wire::write(&mut output, &v).is_err() {
                    let _ = fail.send(Event::Disconnected(generation));
                    break;
                }
            }
        });
        thread::spawn(move || {
            while let Some(v) = wire::read_limited(&mut input, 8 << 20) {
                if v["id"] == "stop" && v.get("method").is_none() {
                    let _ = acknowledge.send(());
                } else if tx.send(Event::Server(generation, v)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Disconnected(generation));
        });
        Ok(Self {
            child,
            outbound,
            ack,
            path,
        })
    }

    pub fn send(&self, msg: Value) -> bool {
        self.outbound.try_send(msg).is_ok()
    }

    pub fn stop(mut self, initialized: bool) {
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        if initialized
            && self.send(json!({"jsonrpc":"2.0","id":"stop","method":"shutdown","params":null}))
        {
            let _ = self.ack.recv_timeout(Duration::from_millis(750));
        }
        self.send(json!({"jsonrpc":"2.0","method":"exit","params":{}}));
        drop(self.outbound);
        let until = Instant::now() + Duration::from_millis(450);
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
