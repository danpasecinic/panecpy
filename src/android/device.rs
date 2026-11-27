use std::collections::VecDeque;
use std::env;
use std::io::Read;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::sync::lock;

const DEVICE_JAR: &str = "/data/local/tmp/panecpy-server.jar";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const STDERR_TAIL: usize = 4096;
const PACKAGE_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

pub struct Settings {
    pub max_size: u32,
    pub max_fps: u32,
    pub bit_rate: u32,
}

pub struct Device {
    adb: PathBuf,
    serial: String,
}

struct Server {
    child: Child,
    port: u16,
    adb: PathBuf,
    serial: String,
    stderr: ServerLog,
}

pub struct Connection {
    pub video: TcpStream,
    pub control: TcpStream,
    server: Server,
}

fn is_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

fn is_safe(ch: char) -> bool {
    !ch.is_control() && !is_format(ch)
}

fn printable(text: &str) -> String {
    text.chars().filter(|&ch| ch == '\n' || ch == '\t' || is_safe(ch)).collect()
}

fn search_path(name: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(extra.iter().cloned())
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn package_dirs() -> [PathBuf; 2] {
    PACKAGE_DIRS.map(PathBuf::from)
}

fn find_adb() -> Result<PathBuf> {
    let sdk = env::var_os("ANDROID_HOME").map(PathBuf::from).unwrap_or_else(|| home().join("Library/Android/sdk"));
    let extra: Vec<PathBuf> = std::iter::once(sdk.join("platform-tools")).chain(package_dirs()).collect();
    search_path("adb", &extra)
        .ok_or_else(|| Error::new("adb not found; install Android platform-tools or set ANDROID_HOME"))
}

fn run(program: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(Error::context(&format!("could not run {}", program.display())))?;
    if !output.status.success() {
        let stderr = printable(String::from_utf8_lossy(&output.stderr).trim());
        return Err(Error::new(format!("{} {} failed: {stderr}", program.display(), args.join(" "))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn ready_serials(listing: &str) -> Vec<String> {
    listing
        .lines()
        .skip(1)
        .filter_map(|line| line.strip_suffix("\tdevice"))
        .filter(|serial| !serial.is_empty() && serial.chars().all(is_safe))
        .map(str::to_owned)
        .collect()
}

fn choose_serial(ready: &[String], requested: Option<&str>) -> Result<String> {
    match (requested, ready) {
        (Some(serial), _) if ready.iter().any(|candidate| candidate == serial) => Ok(serial.to_owned()),
        (Some(serial), _) => Err(Error::new(format!("device {serial} is not connected (ready: {})", list(ready)))),
        (None, [only]) => Ok(only.clone()),
        (None, []) => Err(Error::new("no Android device connected")),
        (None, _) => Err(Error::new(format!("several devices connected, pass --serial: {}", list(ready)))),
    }
}

fn list(serials: &[String]) -> String {
    if serials.is_empty() { "none".into() } else { serials.join(", ") }
}

impl Device {
    pub fn open(requested: Option<&str>) -> Result<Self> {
        let adb = find_adb()?;
        let serial = choose_serial(&ready_serials(&run(&adb, &["devices"])?), requested)?;
        Ok(Self { adb, serial })
    }

    fn adb(&self, args: &[&str]) -> Result<String> {
        let full: Vec<&str> = ["-s", self.serial.as_str()].into_iter().chain(args.iter().copied()).collect();
        run(&self.adb, &full)
    }

    pub fn model(&self) -> String {
        self.adb(&["shell", "getprop", "ro.product.model"])
            .map(|model| printable(model.trim()).replace(['\n', '\t'], " "))
            .ok()
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| self.serial.clone())
    }

    pub fn connect(&self, settings: &Settings) -> Result<Connection> {
        let (jar, version) = scrcpy_server()?;
        self.adb(&["push", &jar.to_string_lossy(), DEVICE_JAR])?;
        let scid = random_scid();
        let socket = format!("localabstract:scrcpy_{scid:08x}");
        let port: u16 = self
            .adb(&["forward", "tcp:0", &socket])?
            .trim()
            .parse()
            .map_err(|_| Error::new("adb forward did not return a port"))?;
        let spawned = Command::new(&self.adb)
            .args(["-s", &self.serial, "shell", &server_command(&version, scid, settings)])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                remove_forward(&self.adb, &self.serial, port);
                return Err(Error::new(format!("could not start the scrcpy server: {error}")));
            }
        };
        let stderr = ServerLog::new();
        if let Some(pipe) = child.stderr.take() {
            drain_into(pipe, stderr.clone());
        }
        let mut server = Server { child, port, adb: self.adb.clone(), serial: self.serial.clone(), stderr };
        let video = open_video(&mut server)?;
        let control =
            TcpStream::connect(("127.0.0.1", port)).map_err(Error::context("could not open the control socket"))?;
        Ok(Connection { video, control, server })
    }
}

fn random_scid() -> u32 {
    let seed = (Instant::now().elapsed().as_nanos() as u64) ^ (u64::from(std::process::id()) << 16);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.subsec_nanos());
    let mixed = (seed ^ u64::from(nanos)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
    (mixed as u32) & 0x7FFF_FFFF
}

fn scrcpy_server() -> Result<(PathBuf, String)> {
    let scrcpy = search_path("scrcpy", &package_dirs())
        .ok_or_else(|| Error::new("scrcpy not found; panecpy uses its server (brew install scrcpy)"))?;
    let version = run(&scrcpy, &["--version"])?
        .split_whitespace()
        .nth(1)
        .map(str::to_owned)
        .ok_or_else(|| Error::new("could not read the scrcpy version"))?;
    let jar = env::var_os("SCRCPY_SERVER_PATH").map(PathBuf::from).unwrap_or_else(|| {
        let real = std::fs::canonicalize(&scrcpy).unwrap_or(scrcpy);
        real.parent().and_then(Path::parent).map(|prefix| prefix.join("share/scrcpy/scrcpy-server")).unwrap_or_default()
    });
    if !jar.is_file() {
        return Err(Error::new(format!("scrcpy server not found at {}; set SCRCPY_SERVER_PATH", jar.display())));
    }
    Ok((jar, version))
}

fn server_command(version: &str, scid: u32, settings: &Settings) -> String {
    let options = [
        format!("scid={scid:08x}"),
        "log_level=warn".into(),
        "tunnel_forward=true".into(),
        "audio=false".into(),
        "control=true".into(),
        "video_codec=h264".into(),
        format!("max_size={}", settings.max_size),
        format!("max_fps={}", settings.max_fps),
        format!("video_bit_rate={}", settings.bit_rate),
        "video_codec_options=profile:int=1".into(),
        "send_device_meta=false".into(),
        "clipboard_autosync=false".into(),
        "stay_awake=true".into(),
        "cleanup=true".into(),
    ];
    format!("CLASSPATH={DEVICE_JAR} app_process / com.genymobile.scrcpy.Server {version} {}", options.join(" "))
}

fn drain_into(mut pipe: impl Read + Send + 'static, log: ServerLog) {
    thread::spawn(move || {
        let mut buffer = [0u8; 1024];
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                return;
            }
            let mut tail = lock(&log.0);
            tail.extend(&buffer[..read]);
            let excess = tail.len().saturating_sub(STDERR_TAIL);
            tail.drain(..excess);
        }
    });
}

#[derive(Clone)]
pub struct ServerLog(Arc<Mutex<VecDeque<u8>>>);

impl ServerLog {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL))))
    }

    pub fn tail(&self) -> String {
        let bytes: Vec<u8> = lock(&self.0).iter().copied().collect();
        printable(String::from_utf8_lossy(&bytes).trim())
    }
}

fn open_video(server: &mut Server) -> Result<TcpStream> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = server.child.try_wait() {
            thread::sleep(POLL_INTERVAL);
            return Err(Error::new(format!("scrcpy server exited ({status}): {}", server.stderr.tail())));
        }
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", server.port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut dummy_byte = [0u8; 1];
            if matches!(stream.read(&mut dummy_byte), Ok(1)) {
                let _ = stream.set_read_timeout(None);
                return Ok(stream);
            }
        }
        thread::sleep(POLL_INTERVAL);
    }
    Err(Error::new("timed out waiting for the scrcpy server"))
}

fn remove_forward(adb: &Path, serial: &str, port: u16) {
    let _ = Command::new(adb)
        .args(["-s", serial, "forward", "--remove", &format!("tcp:{port}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

impl Connection {
    pub fn shutdown_sockets(&self) {
        let _ = self.video.shutdown(Shutdown::Both);
        let _ = self.control.shutdown(Shutdown::Both);
    }

    pub fn server_log(&self) -> ServerLog {
        self.server.stderr.clone()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shutdown_sockets();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        remove_forward(&self.adb, &self.serial, self.port);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serials(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn ready_serials_skip_offline_and_unauthorized() {
        let listing = "List of devices attached\nA1\tdevice\nB2\tunauthorized\nC3\toffline\nD4\tdevice\n";
        assert_eq!(ready_serials(listing), serials(&["A1", "D4"]));
    }

    #[test]
    fn single_device_is_chosen_automatically() {
        assert_eq!(choose_serial(&serials(&["A1"]), None).unwrap(), "A1");
    }

    #[test]
    fn several_devices_need_a_serial() {
        let error = choose_serial(&serials(&["A1", "B2"]), None).unwrap_err();
        assert!(error.0.contains("--serial"));
        assert_eq!(choose_serial(&serials(&["A1", "B2"]), Some("B2")).unwrap(), "B2");
    }

    #[test]
    fn missing_devices_are_reported() {
        assert!(choose_serial(&[], None).unwrap_err().0.contains("no Android device"));
        assert!(choose_serial(&serials(&["A1"]), Some("Z9")).unwrap_err().0.contains("not connected"));
    }

    #[test]
    fn server_command_matches_scrcpy_protocol_options() {
        let command = server_command("5.0.1", 0x1234, &Settings { max_size: 1600, max_fps: 60, bit_rate: 8_000_000 });
        assert!(
            command.starts_with(&format!("CLASSPATH={DEVICE_JAR} app_process / com.genymobile.scrcpy.Server 5.0.1 "))
        );
        for option in [
            "scid=00001234",
            "tunnel_forward=true",
            "audio=false",
            "max_size=1600",
            "max_fps=60",
            "send_device_meta=false",
        ] {
            assert!(command.split(' ').any(|part| part == option), "missing {option}");
        }
    }

    #[test]
    fn device_text_loses_escape_sequences() {
        assert_eq!(printable("Pixel\x1b]0;owned\x07 10\n\u{9b}2J"), "Pixel]0;owned 10\n2J");
    }

    #[test]
    fn device_text_loses_bidi_overrides() {
        assert_eq!(printable("abc\u{202E}fed\u{200B}"), "abcfed");
    }

    #[test]
    fn serials_with_control_or_bidi_characters_are_ignored() {
        let listing = "List of devices attached\nGOOD1\tdevice\nBAD\x1b[2J\tdevice\nEVIL\u{202E}\tdevice\n";
        assert_eq!(ready_serials(listing), serials(&["GOOD1"]));
    }

    #[test]
    fn scid_fits_in_31_bits() {
        assert!(random_scid() <= 0x7FFF_FFFF);
    }
}
