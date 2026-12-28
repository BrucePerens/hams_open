// SPDX-License-Identifier: AGPL-3.0-or-later
//! Starts, stops and reports the stand-alone hub's two programs (`hostapd`, `dnsmasq`). Fixed programs with fixed argument lists, no shell. Configuration files
//! and pid files live in one root-owned directory (`/run/hams-relay-broker/hub`); both programs daemonise themselves, so they outlive the broker's idle exit and
//! their pid files are the only state. A pid is trusted only while `/proc/<pid>/comm` still names the program.

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;

/// Where the hub's programs and files are.
// [@ANCHOR: hub_runner_hub_runner_struct]
#[derive(Debug, Clone)]
pub struct HubRunner {
    /// Configuration and pid files.
    pub dir: PathBuf,
    /// The access-point program.
    pub hostapd: PathBuf,
    /// The DHCP and DNS program.
    pub dnsmasq: PathBuf,
    /// The `ip` program, used to give the wifi interface the hub's address.
    pub ip: PathBuf,
    /// Where the kernel lists network interfaces; a wireless one has a `wireless` or `phy80211` entry here.
    pub sys_net: PathBuf,
}

impl Default for HubRunner {
    fn default() -> HubRunner {
        HubRunner {
            dir: PathBuf::from("/run/hams-relay-broker/hub"),
            hostapd: PathBuf::from("/usr/sbin/hostapd"),
            dnsmasq: PathBuf::from("/usr/sbin/dnsmasq"),
            ip: PathBuf::from("/usr/sbin/ip"),
            sys_net: PathBuf::from("/sys/class/net"),
        }
    }
}

/// The pid in a pid file, if the file holds a number.
fn read_pid(path: &Path) -> Option<i32> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|p| *p > 1)
}

/// True when `pid` is a live process whose name is `comm`.
fn is_running(pid: i32, comm: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|name| name.trim() == comm)
        .unwrap_or(false)
}

// [@ANCHOR: relay_broker_hub_runner_terminate_and_wait]
/// Sends SIGTERM to each live `(pid, comm)` and waits up to five seconds for all of them to exit, so a restart does not race the old process for port 53 or the interface.
fn terminate_and_wait(targets: &[(i32, &str)]) {
    for (pid, _) in targets {
        let _ = kill(Pid::from_raw(*pid), Signal::SIGTERM);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while targets.iter().any(|(pid, comm)| is_running(*pid, comm))
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

// [@ANCHOR: relay_broker_hub_runner_write_private]
/// Writes a file readable by root only.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())
}

impl HubRunner {
    fn pid_file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.pid"))
    }

    // [@ANCHOR: relay_broker_hub_runner_run]
    /// Runs one program to completion with a cleared environment and a fixed PATH; a non-zero exit is an error naming the program.
    fn run(&self, program: &Path, args: &[&std::ffi::OsStr]) -> io::Result<()> {
        let status = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{} exited with {status}",
                program.display()
            )))
        }
    }

    /// Whether `hostapd` and `dnsmasq` are running; the second is also true while a takeover `dnsmasq` runs.
    pub fn status(&self) -> (bool, bool) {
        let up = |file: &str, comm: &str| {
            read_pid(&self.pid_file(file)).is_some_and(|pid| is_running(pid, comm))
        };
        (
            up("hostapd", "hostapd"),
            up("dnsmasq", "dnsmasq") || up("takeover", "dnsmasq"),
        )
    }

    // [@ANCHOR: relay_broker_hub_runner_takeover_start]
    /// Phase 0: writes the takeover configuration and starts one `dnsmasq` on the user's own subnet. Unlike `start` it touches no address and no access point: the
    /// interface already carries the hub's fixed address.
    pub fn takeover_start(&self, dnsmasq_conf: &str) -> io::Result<()> {
        self.takeover_stop()?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let conf = self.dir.join("takeover.conf");
        write_private(&conf, dnsmasq_conf)?;
        let conf_arg = format!("--conf-file={}", conf.display());
        let pid_arg = format!("--pid-file={}", self.pid_file("takeover").display());
        let started = self.run(
            &self.dnsmasq,
            &[
                std::ffi::OsStr::new(&conf_arg),
                std::ffi::OsStr::new(&pid_arg),
            ],
        );
        if started.is_err() {
            let _ = self.takeover_stop();
        }
        started
    }

    // [@ANCHOR: relay_broker_hub_runner_takeover_stop]
    /// Stops the takeover `dnsmasq` and removes its files; the interface address is left alone. Stopping when it is not running succeeds.
    pub fn takeover_stop(&self) -> io::Result<()> {
        if let Some(pid) =
            read_pid(&self.pid_file("takeover")).filter(|p| is_running(*p, "dnsmasq"))
        {
            terminate_and_wait(&[(pid, "dnsmasq")]);
        }
        for file in ["takeover.conf", "takeover.pid"] {
            match fs::remove_file(self.dir.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    // [@ANCHOR: relay_broker_hub_runner_start]
    /// Writes the two configuration files, gives the interface the hub's /24 address and starts both programs. A failure stops what was started.
    pub fn start(
        &self,
        hostapd_conf: &str,
        dnsmasq_conf: &str,
        interface: &str,
        address: Ipv4Addr,
    ) -> io::Result<()> {
        let nic = self.sys_net.join(interface);
        if !nic.join("wireless").exists() && !nic.join("phy80211").exists() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{interface} is not a wireless interface"),
            ));
        }
        self.stop()?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let hostapd_path = self.dir.join("hostapd.conf");
        let dnsmasq_path = self.dir.join("dnsmasq.conf");
        write_private(&hostapd_path, hostapd_conf)?;
        write_private(&dnsmasq_path, dnsmasq_conf)?;
        write_private(&self.dir.join("interface"), interface)?;
        let started = (|| {
            use std::ffi::OsStr;
            let cidr = format!("{address}/24");
            self.run(
                &self.ip,
                &["addr", "replace", &cidr, "dev", interface].map(OsStr::new),
            )?;
            self.run(&self.ip, &["link", "set", interface, "up"].map(OsStr::new))?;
            let hostapd_pid = self.pid_file("hostapd");
            self.run(
                &self.hostapd,
                &[
                    OsStr::new("-B"),
                    OsStr::new("-P"),
                    hostapd_pid.as_os_str(),
                    hostapd_path.as_os_str(),
                ],
            )?;
            let conf_arg = format!("--conf-file={}", dnsmasq_path.display());
            let pid_arg = format!("--pid-file={}", self.pid_file("dnsmasq").display());
            self.run(
                &self.dnsmasq,
                &[OsStr::new(&conf_arg), OsStr::new(&pid_arg)],
            )
        })();
        if let Err(e) = started {
            let _ = self.stop();
            return Err(e);
        }
        Ok(())
    }

    // [@ANCHOR: relay_broker_hub_runner_bridged_ap_start]
    /// Writes `hostapd.conf` and starts only `hostapd -B` (its `bridge=` line adds the wifi interface to the owner's bridge). No address is set and no `dnsmasq` runs.
    pub fn bridged_ap_start(&self, hostapd_conf: &str, interface: &str) -> io::Result<()> {
        let nic = self.sys_net.join(interface);
        if !nic.join("wireless").exists() && !nic.join("phy80211").exists() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{interface} is not a wireless interface"),
            ));
        }
        self.stop()?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let hostapd_path = self.dir.join("hostapd.conf");
        write_private(&hostapd_path, hostapd_conf)?;
        let hostapd_pid = self.pid_file("hostapd");
        let started = self.run(
            &self.hostapd,
            &[
                std::ffi::OsStr::new("-B"),
                std::ffi::OsStr::new("-P"),
                hostapd_pid.as_os_str(),
                hostapd_path.as_os_str(),
            ],
        );
        if started.is_err() {
            let _ = self.stop();
        }
        started
    }

    // [@ANCHOR: relay_broker_hub_runner_stop]
    /// Stops both programs and removes the files and the interface address. Stopping a hub that is not running succeeds.
    pub fn stop(&self) -> io::Result<()> {
        let live: Vec<(i32, &str)> = ["hostapd", "dnsmasq"]
            .into_iter()
            .filter_map(|name| {
                read_pid(&self.pid_file(name))
                    .filter(|p| is_running(*p, name))
                    .map(|p| (p, name))
            })
            .collect();
        terminate_and_wait(&live);
        if let Ok(interface) = fs::read_to_string(self.dir.join("interface")) {
            let interface = interface.trim();
            if crate::hub::plain_interface_name(interface) {
                let _ = self.run(
                    &self.ip,
                    &["addr", "flush", "dev", interface].map(std::ffi::OsStr::new),
                );
            }
        }
        for file in [
            "hostapd.conf",
            "dnsmasq.conf",
            "interface",
            "hostapd.pid",
            "dnsmasq.pid",
        ] {
            match fs::remove_file(self.dir.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: hub_runner_hub_runner_struct]
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A test thread that forks while another test has a file open for writing hands the child a copy of that
    /// descriptor until the child execs, and exec of the file then fails with ETXTBSY ("Text file busy").
    /// Once nobody has the file open for writing it cannot happen again, so run the file once, harmlessly, until
    /// the exec works: after that the test's own exec is deterministic.
    fn wait_until_executable(path: &Path, args: &[&str]) {
        for _ in 0..2000 {
            match Command::new(path)
                .args(args)
                .env("HUB_TEST_PROBE", "1")
                .status()
            {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                other => {
                    other.unwrap();
                    return;
                }
            }
        }
        panic!("{} stayed busy", path.display());
    }

    fn script(path: &Path, body: &str) {
        fs::write(
            path,
            format!("#!/bin/sh\n[ -z \"$HUB_TEST_PROBE\" ] || exit 0\n{body}\n"),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_executable(path, &[]);
    }

    /// A runner whose "hostapd" and "dnsmasq" are scripts that start a copy of `sleep` named like the real program and write its pid file.
    fn fake(tag: &str) -> (HubRunner, crate::testdir::TestDir) {
        let root = crate::testdir::TestDir::new(&format!("hub_{tag}"));
        let sleep = ["/usr/bin/sleep", "/bin/sleep"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .unwrap();
        for name in ["hostapd", "dnsmasq"] {
            fs::create_dir_all(root.join(format!("d_{name}"))).unwrap();
            let copy = root.join(format!("d_{name}/{name}"));
            fs::copy(sleep, &copy).unwrap();
            wait_until_executable(&copy, &["0"]);
        }
        script(
            &root.join("fake_hostapd"),
            &format!(
                "{}/d_hostapd/hostapd 300 >/dev/null 2>&1 &\necho $! > \"$3\"",
                root.display()
            ),
        );
        script(
            &root.join("fake_dnsmasq"),
            &format!(
                "{}/d_dnsmasq/dnsmasq 300 >/dev/null 2>&1 &\necho $! > \"${{2#--pid-file=}}\"",
                root.display()
            ),
        );
        script(
            &root.join("fake_ip"),
            "echo \"$@\" >> \"$(dirname \"$0\")/ip.log\"",
        );
        let runner = HubRunner {
            dir: root.join("hub"),
            hostapd: root.join("fake_hostapd"),
            dnsmasq: root.join("fake_dnsmasq"),
            ip: root.join("fake_ip"),
            sys_net: root.join("sys_net"),
        };
        fs::create_dir_all(root.join("sys_net/wlan0/wireless")).unwrap();
        fs::create_dir_all(root.join("sys_net/eth0")).unwrap();
        (runner, root)
    }

    // Tests [@ANCHOR: relay_broker_hub_runner_write_private]
    // Tests [@ANCHOR: relay_broker_hub_runner_run]
    // Tests [@ANCHOR: relay_broker_hub_runner_start]
    // Tests [@ANCHOR: relay_broker_hub_runner_stop]
    #[test]
    fn start_runs_both_programs_and_stop_ends_them_and_removes_the_files() {
        let (hub, root) = fake("cycle");
        assert_eq!(hub.status(), (false, false));
        hub.stop().unwrap();
        hub.start(
            "interface=wlan0\n",
            "interface=wlan0\n",
            "wlan0",
            Ipv4Addr::new(192, 168, 50, 1),
        )
        .unwrap();
        // A backgrounded process may not have exec'd yet when its starter exits.
        for _ in 0..100 {
            if hub.status() == (true, true) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(hub.status(), (true, true));
        let mode = fs::metadata(hub.dir.join("hostapd.conf"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "configuration is private");
        let ip = fs::read_to_string(root.join("ip.log")).unwrap();
        assert!(
            ip.contains("addr replace 192.168.50.1/24 dev wlan0"),
            "{ip}"
        );
        hub.stop().unwrap();
        // The signalled processes may take a moment to leave /proc.
        for _ in 0..50 {
            if hub.status() == (false, false) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!hub.dir.join("hostapd.conf").exists());
        let ip = fs::read_to_string(root.join("ip.log")).unwrap();
        assert!(ip.contains("addr flush dev wlan0"), "{ip}");
    }

    // Tests [@ANCHOR: relay_broker_hub_runner_stop]
    // Tests [@ANCHOR: relay_broker_hub_runner_takeover_stop]
    // Tests [@ANCHOR: relay_broker_hub_runner_terminate_and_wait]
    #[test]
    fn stop_returns_only_after_a_slow_program_has_exited() {
        let (hub, root) = fake("slow_exit");
        // A "dnsmasq" (a copy of the shell) that takes a second to leave after SIGTERM, as a real one releasing port 53 may.
        let sh = root.join("d_dnsmasq/dnsmasq");
        fs::copy("/bin/sh", &sh).unwrap();
        fs::set_permissions(&sh, fs::Permissions::from_mode(0o755)).unwrap();
        script(
            &root.join("fake_dnsmasq"),
            &format!(
                "{} -c 'trap \"sleep 1; exit 0\" TERM; while :; do sleep 0.05; done' >/dev/null 2>&1 &\necho $! > \"${{2#--pid-file=}}\"",
                sh.display()
            ),
        );
        for stop in [0, 1] {
            hub.takeover_start("interface=wlan0\n").unwrap();
            for _ in 0..100 {
                if hub.status().1 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // Let the shell install its trap.
            std::thread::sleep(std::time::Duration::from_millis(300));
            let pid = read_pid(&hub.pid_file("takeover")).unwrap();
            if stop == 0 {
                hub.takeover_stop().unwrap();
            } else {
                fs::write(hub.pid_file("dnsmasq"), pid.to_string()).unwrap();
                hub.stop().unwrap();
            }
            assert!(
                !is_running(pid, "dnsmasq"),
                "stop returned while the old program was still running"
            );
        }
    }

    // Tests [@ANCHOR: relay_broker_hub_runner_start]
    #[test]
    fn a_hub_will_not_start_on_an_interface_that_is_not_wireless() {
        let (hub, root) = fake("not_wireless");
        for name in ["eth0", "nonexistent"] {
            let e = hub
                .start("a\n", "b\n", name, Ipv4Addr::new(192, 168, 50, 1))
                .unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        }
        assert_eq!(hub.status(), (false, false));
        assert!(!root.join("ip.log").exists(), "no ip command ran");
        assert!(!hub.dir.join("hostapd.conf").exists());
    }

    // Tests [@ANCHOR: relay_broker_hub_runner_bridged_ap_start]
    #[test]
    fn a_bridged_access_point_runs_only_hostapd_and_sets_no_address() {
        let (hub, root) = fake("bridged");
        for name in ["eth0", "nonexistent"] {
            let e = hub.bridged_ap_start("a\n", name).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        }
        hub.bridged_ap_start("interface=wlan0\nbridge=br0\n", "wlan0")
            .unwrap();
        // The fake program renames itself by exec after the script returns; wait for that, not for a fixed time.
        for _ in 0..100 {
            if hub.status() == (true, false) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(hub.status(), (true, false), "hostapd only");
        assert!(!root.join("ip.log").exists(), "no ip command ran");
        assert!(hub.dir.join("hostapd.conf").exists());
        assert!(!hub.dir.join("dnsmasq.conf").exists());
        hub.stop().unwrap();
        assert_eq!(hub.status(), (false, false));
        assert!(!hub.dir.join("hostapd.conf").exists());
        assert!(
            !root.join("ip.log").exists(),
            "stop does not touch an address it never set"
        );
    }

    // Tests [@ANCHOR: relay_broker_hub_runner_takeover_start]
    // Tests [@ANCHOR: relay_broker_hub_runner_takeover_stop]
    #[test]
    fn a_takeover_runs_only_dnsmasq_and_leaves_the_interface_address_alone() {
        let (hub, root) = fake("takeover");
        hub.takeover_start("interface=br0\n").unwrap();
        for _ in 0..100 {
            if hub.status() == (false, true) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(hub.status(), (false, true));
        assert!(hub.dir.join("takeover.conf").exists());
        hub.takeover_stop().unwrap();
        for _ in 0..50 {
            if hub.status() == (false, false) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(hub.status(), (false, false));
        assert!(!hub.dir.join("takeover.conf").exists());
        let ip = fs::read_to_string(root.join("ip.log")).unwrap_or_default();
        assert_eq!(ip, "", "the takeover never runs ip: {ip}");
        hub.takeover_stop().unwrap();
    }

    #[test]
    fn a_pid_that_is_not_the_program_is_never_signalled_or_reported() {
        let (hub, _root) = fake("stale");
        fs::create_dir_all(&hub.dir).unwrap();
        // Our own pid is alive but is not "hostapd".
        fs::write(hub.pid_file("hostapd"), std::process::id().to_string()).unwrap();
        assert_eq!(hub.status(), (false, false));
        hub.stop().unwrap();
        assert!(!hub.pid_file("hostapd").exists());
    }

    #[test]
    fn a_program_that_fails_to_start_leaves_nothing_behind() {
        let (mut hub, root) = fake("fail");
        script(&root.join("fake_dnsmasq"), "exit 3");
        hub.dnsmasq = root.join("fake_dnsmasq");
        let err = hub
            .start("a\n", "b\n", "wlan0", Ipv4Addr::new(192, 168, 50, 1))
            .unwrap_err();
        assert!(err.to_string().contains("exited"), "{err}");
        assert!(!hub.dir.join("dnsmasq.conf").exists());
        // The hostapd that did start was stopped again.
        for _ in 0..50 {
            if !hub.status().0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(hub.status(), (false, false));
    }
}
