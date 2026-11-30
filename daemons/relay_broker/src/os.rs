// SPDX-License-Identifier: AGPL-3.0-or-later
//! The OS layer behind a trait, so the policy and the server are tested with an in-process fake
//! and so a macOS (XPC, Mach ports) or Windows (named pipes, `DuplicateHandle`) implementation
//! can follow without touching the policy. `LinuxOs` (here) and `MacOs` (`os_macos.rs`) are the real Unix implementations; `NativeOs` names the one for the build target. Linux's sysfs
//! and group-file roots are parameters, so device enumeration is tested against a temporary
//! directory shaped like `/sys` and never needs root.

#[cfg(target_os = "linux")]
use std::fs;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
use nix::fcntl::{fcntl, open, FcntlArg, OFlag};
use nix::sys::socket::{getsockopt, sockopt};
#[cfg(target_os = "linux")]
use nix::sys::stat::{fstat, lstat, Mode};
use nix::sys::stat::{FileStat, SFlag};

#[cfg(target_os = "linux")]
use crate::wire::DeviceClass;
use crate::wire::DeviceDescriptor;

/// What the OS layer could find out about the USB identity behind a device node.
// [@ANCHOR: os_usb_identity_enum]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbIdentity {
    /// A USB device: vendor id, product id, product string.
    Usb(u16, u16, String),
    /// Readable, and not USB (a legacy serial port, a PCI sound card, a virtual console), or a
    /// node name with no sysfs home.
    NotUsb,
    /// The node's sysfs entry cannot be read (sysfs not mounted, hidden from a container).
    Unreadable,
}

/// The credentials of the process at the other end of a Unix socket.
// [@ANCHOR: os_peer_struct]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    /// Effective UID.
    pub uid: u32,
    /// Effective GID.
    pub gid: u32,
    /// Process id (informational; a pid can be reused).
    pub pid: i32,
}

/// What a filesystem node is, as far as the policy cares.
// [@ANCHOR: os_node_kind_enum]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A character device with its major and minor numbers.
    Char {
        /// Device major.
        major: u32,
        /// Device minor.
        minor: u32,
    },
    /// A block device (disk): always refused.
    Block,
    /// A directory.
    Dir,
    /// A symbolic link (checked with lstat, so never followed).
    Symlink,
    /// Anything else (regular file, fifo, socket).
    Other,
    /// Does not exist or cannot be examined.
    Missing,
}

/// Everything the broker asks of the operating system.
pub trait Os {
    /// SO_PEERCRED (or the platform equivalent) of a connected socket.
    fn peer_credentials(&self, socket: BorrowedFd<'_>) -> io::Result<Peer>;
    /// The kind of the node at `path` without following a final symlink.
    fn node_kind(&self, path: &Path) -> NodeKind;
    /// Opens `path` with `O_NOFOLLOW | O_CLOEXEC | O_NOCTTY` and returns the descriptor.
    fn open_device(&self, path: &Path, read_only: bool) -> io::Result<OwnedFd>;
    /// The kind of an already-open descriptor (the post-open TOCTOU check).
    fn fd_kind(&self, fd: BorrowedFd<'_>) -> NodeKind;
    /// USB vendor and product ids and the product string of the device behind a node, if USB
    /// (the manufacturer string is in the device list only). `Unreadable` when the node has a
    /// sysfs name but sysfs cannot be read for it, so nothing can be said about its USB identity.
    fn usb_identity(&self, path: &Path) -> UsbIdentity;
    /// Read-only enumeration of serial and audio nodes.
    fn list_devices(&self) -> Vec<DeviceDescriptor>;
    /// The account name of a UID.
    fn username(&self, uid: u32) -> Option<String>;
    /// The supplementary groups of an account.
    fn groups_of(&self, user: &str) -> Vec<String>;
    /// Adds an account to a group. Only reached when the config enables apply.
    fn add_to_group(&self, user: &str, group: &str) -> io::Result<()>;
    /// A UDP socket bound to the wildcard address on `port` (dual stack where the kernel allows it).
    fn bind_udp(&self, port: u16) -> io::Result<OwnedFd>;
    /// A broadcast-capable IPv4 UDP socket on port 68 bound to one interface only (`SO_BINDTODEVICE`).
    fn bind_dhcp_client(&self, interface: &str) -> io::Result<OwnedFd>;
    /// Writes the hub's two configuration files and starts its programs.
    fn hub_start(
        &self,
        hostapd_conf: &str,
        dnsmasq_conf: &str,
        interface: &str,
        address: std::net::Ipv4Addr,
    ) -> io::Result<()>;
    /// Stops the hub's programs and removes its files.
    fn hub_stop(&self) -> io::Result<()>;
    /// Writes `hostapd.conf` (with `bridge=`) and starts only the access point; no address, no DHCP.
    fn hub_bridged_ap_start(&self, hostapd_conf: &str, interface: &str) -> io::Result<()>;
    /// Writes the takeover configuration and starts `dnsmasq` on the user's own subnet (no access point, no address change).
    fn hub_takeover_start(&self, dnsmasq_conf: &str) -> io::Result<()>;
    /// Stops the takeover `dnsmasq`.
    fn hub_takeover_stop(&self) -> io::Result<()>;
    /// Whether the hub's access point and DHCP/DNS programs are running.
    fn hub_status(&self) -> (bool, bool);
    /// Upgrades the installed relay package through the system package manager.
    fn update_package(&self) -> io::Result<()>;
    /// Asks for a clean power-off of the machine.
    fn poweroff(&self) -> io::Result<()>;
    /// The system clock, Unix seconds.
    fn system_time_unix_secs(&self) -> u64;
    /// Steps the system clock (needs `CAP_SYS_TIME`).
    fn set_system_time(&self, unix_secs: u64) -> io::Result<()>;
}

/// The Linux implementation: sysfs for enumeration, `/etc/group` for membership.
// [@ANCHOR: os_linux_os_struct]
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct LinuxOs {
    /// Normally `/sys`.
    pub sysfs_root: PathBuf,
    /// Normally `/etc/group`.
    pub group_file: PathBuf,
    /// The stand-alone hub's programs and files.
    pub hub: crate::hub_runner::HubRunner,
    /// Normally `/var/lib/hams-relay-broker/update-requested`: the file `update_package` creates; the relay package's root-owned
    /// `hams-relay-update.path` unit watches it and runs the package upgrade, because this unprivileged service cannot.
    pub update_request: PathBuf,
    /// Normally `/var/lib/hams-relay-broker/poweroff-requested`: the file `poweroff` creates; the relay package's root-owned
    /// `hams-relay-poweroff.path` unit watches it and runs `systemctl poweroff`, because this service holds no right to.
    pub poweroff_request: PathBuf,
}

#[cfg(target_os = "linux")]
impl Default for LinuxOs {
    fn default() -> LinuxOs {
        LinuxOs {
            sysfs_root: PathBuf::from("/sys"),
            group_file: PathBuf::from("/etc/group"),
            hub: crate::hub_runner::HubRunner::default(),
            update_request: PathBuf::from("/var/lib/hams-relay-broker/update-requested"),
            poweroff_request: PathBuf::from("/var/lib/hams-relay-broker/poweroff-requested"),
        }
    }
}

// [@ANCHOR: relay_broker_kind_of_mode]
/// Maps `st_mode`/`st_rdev` to a `NodeKind`.
fn kind_of_mode(mode: u32, rdev: u64) -> NodeKind {
    let mode = nix::libc::mode_t::try_from(mode).unwrap_or(0);
    match SFlag::from_bits_truncate(mode) & SFlag::S_IFMT {
        SFlag::S_IFCHR => NodeKind::Char {
            major: dev_major(rdev),
            minor: dev_minor(rdev),
        },
        SFlag::S_IFBLK => NodeKind::Block,
        SFlag::S_IFDIR => NodeKind::Dir,
        SFlag::S_IFLNK => NodeKind::Symlink,
        _ => NodeKind::Other,
    }
}

// [@ANCHOR: relay_broker_kind_of_stat]
/// `kind_of_mode` of a `stat` result (the field types differ between Linux and macOS).
pub(crate) fn kind_of_stat(st: &FileStat) -> NodeKind {
    // `st_mode` is `u32` on Linux and `u16` on macOS.
    #[allow(clippy::useless_conversion)]
    let mode = u32::from(st.st_mode);
    // macOS `dev_t` is a signed 32-bit number whose top bit can be set by a high major.
    #[cfg(target_os = "macos")]
    let rdev = u64::from(st.st_rdev as u32);
    #[cfg(not(target_os = "macos"))]
    let rdev = st.st_rdev;
    kind_of_mode(mode, rdev)
}

/// Device major of an `st_rdev`.
#[cfg(target_os = "linux")]
fn dev_major(rdev: u64) -> u32 {
    nix::sys::stat::major(rdev) as u32
}

/// Device minor of an `st_rdev`.
#[cfg(target_os = "linux")]
fn dev_minor(rdev: u64) -> u32 {
    nix::sys::stat::minor(rdev) as u32
}

/// Device major of an `st_rdev` (macOS: the top byte).
#[cfg(target_os = "macos")]
fn dev_major(rdev: u64) -> u32 {
    ((rdev >> 24) & 0xff) as u32
}

/// Device minor of an `st_rdev` (macOS: the low 24 bits).
#[cfg(target_os = "macos")]
fn dev_minor(rdev: u64) -> u32 {
    (rdev & 0x00ff_ffff) as u32
}

// [@ANCHOR: relay_broker_socket_peer]
/// The credentials of the process that created the other end of a connected Unix socket: `SO_PEERCRED` on Linux,
/// `LOCAL_PEERCRED` (uid, first group) and `LOCAL_PEERPID` on macOS.
pub fn socket_peer(socket: BorrowedFd<'_>) -> io::Result<Peer> {
    #[cfg(target_os = "linux")]
    {
        let cred = getsockopt(&socket, sockopt::PeerCredentials).map_err(io::Error::from)?;
        Ok(Peer {
            uid: cred.uid(),
            gid: cred.gid(),
            pid: cred.pid(),
        })
    }
    #[cfg(target_os = "macos")]
    {
        let cred = getsockopt(&socket, sockopt::LocalPeerCred).map_err(io::Error::from)?;
        let pid = getsockopt(&socket, sockopt::LocalPeerPid).map_err(io::Error::from)?;
        Ok(Peer {
            uid: cred.uid(),
            gid: cred.groups().first().copied().unwrap_or(u32::MAX),
            pid,
        })
    }
}

// [@ANCHOR: relay_broker_bind_udp_dual_or_v4]
/// Tries `v6` (dual stack); when IPv6 is not usable here (`EAFNOSUPPORT` from the socket or from the bind: a kernel or
/// namespace with IPv6 disabled, found on a Jetson 2026-11-29) binds plain IPv4 on every address instead. Any other error is returned.
#[cfg(target_os = "linux")]
fn bind_udp_dual_or_v4(port: u16, v6: impl Fn(u16) -> io::Result<OwnedFd>) -> io::Result<OwnedFd> {
    use nix::sys::socket::{bind, socket, AddressFamily, SockFlag, SockType, SockaddrIn};
    match v6(port) {
        Err(e) if e.raw_os_error() == Some(nix::errno::Errno::EAFNOSUPPORT as i32) => {
            let fd = socket(
                AddressFamily::Inet,
                SockType::Datagram,
                SockFlag::SOCK_CLOEXEC,
                None,
            )
            .map_err(io::Error::from)?;
            let addr = SockaddrIn::from(std::net::SocketAddrV4::new(
                std::net::Ipv4Addr::UNSPECIFIED,
                port,
            ));
            bind(std::os::fd::AsRawFd::as_raw_fd(&fd), &addr).map_err(io::Error::from)?;
            Ok(fd)
        }
        other => other,
    }
}

// [@ANCHOR: relay_broker_bind_udp_v6]
/// The dual-stack IPv6 socket on `port`.
#[cfg(target_os = "linux")]
fn bind_udp_v6(port: u16) -> io::Result<OwnedFd> {
    use nix::sys::socket::{
        bind, setsockopt, socket, AddressFamily, SockFlag, SockType, SockaddrIn6,
    };
    let fd = socket(
        AddressFamily::Inet6,
        SockType::Datagram,
        SockFlag::SOCK_CLOEXEC,
        None,
    )
    .map_err(io::Error::from)?;
    setsockopt(&fd, sockopt::Ipv6V6Only, &false).map_err(io::Error::from)?;
    let addr = SockaddrIn6::from(std::net::SocketAddrV6::new(
        std::net::Ipv6Addr::UNSPECIFIED,
        port,
        0,
        0,
    ));
    bind(std::os::fd::AsRawFd::as_raw_fd(&fd), &addr).map_err(io::Error::from)?;
    Ok(fd)
}

/// The OS layer of the build target.
#[cfg(target_os = "linux")]
// [@ANCHOR: relay_broker_native_os_linux_type]
pub type NativeOs = LinuxOs;
/// The OS layer of the build target.
#[cfg(target_os = "macos")]
// [@ANCHOR: relay_broker_native_os_macos_type]
pub type NativeOs = crate::os_macos::MacOs;

// [@ANCHOR: relay_broker_read_hex_u16]
/// Reads a sysfs attribute holding a hexadecimal id (`idVendor`, `idProduct`).
#[cfg(target_os = "linux")]
fn read_hex_u16(path: &Path) -> Option<u16> {
    let text = fs::read_to_string(path).ok()?;
    u16::from_str_radix(text.trim(), 16).ok()
}

// [@ANCHOR: relay_broker_usb_identity_from_sysfs]
/// Walks up from a sysfs device directory (at most eight levels) to the USB device that holds
/// `idVendor`/`idProduct`, and returns them with the product and manufacturer strings.
#[cfg(target_os = "linux")]
fn usb_identity_from_sysfs(device_dir: &Path) -> Option<(u16, u16, String, String)> {
    let mut dir = fs::canonicalize(device_dir).ok()?;
    for _ in 0..8 {
        if let (Some(vid), Some(pid)) = (
            read_hex_u16(&dir.join("idVendor")),
            read_hex_u16(&dir.join("idProduct")),
        ) {
            let attribute = |name: &str| {
                fs::read_to_string(dir.join(name))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default()
            };
            return Some((vid, pid, attribute("product"), attribute("manufacturer")));
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

#[cfg(target_os = "linux")]
impl LinuxOs {
    // [@ANCHOR: relay_broker_linux_sysfs_dir_for]
    /// The sysfs class directory of a device node: `/dev/ttyUSB0` is `class/tty/ttyUSB0`,
    /// `/dev/snd/pcmC1D0c` is `class/sound/pcmC1D0c`. `None` for anything else.
    fn sysfs_dir_for(&self, path: &Path) -> Option<PathBuf> {
        let rel = path.strip_prefix("/dev").ok()?;
        let mut parts = rel.components().filter_map(|c| c.as_os_str().to_str());
        match (parts.next(), parts.next(), parts.next()) {
            (Some(name), None, _) if name.starts_with("tty") => {
                Some(self.sysfs_root.join("class/tty").join(name))
            }
            (Some("snd"), Some(name), None) => Some(self.sysfs_root.join("class/sound").join(name)),
            _ => None,
        }
    }

    // [@ANCHOR: relay_broker_linux_scan_class]
    /// Lists one sysfs class directory. `keep` decides by entry name; `dev_dir` is where the
    /// node lives. Only entries with a `device` link (real hardware, not virtual consoles) count.
    fn scan_class(
        &self,
        class: DeviceClass,
        sys_class: &str,
        dev_dir: &str,
        keep: fn(&str) -> bool,
    ) -> Vec<DeviceDescriptor> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(self.sysfs_root.join(sys_class)) else {
            return out;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| keep(n))
            .collect();
        names.sort();
        for name in names.into_iter().take(crate::wire::MAX_DEVICES) {
            let sys_dir = self.sysfs_root.join(sys_class).join(&name);
            if !sys_dir.join("device").exists() {
                continue;
            }
            let (vid, pid, product, manufacturer) = usb_identity_from_sysfs(
                &sys_dir.join("device"),
            )
            .unwrap_or((0, 0, String::new(), String::new()));
            out.push(DeviceDescriptor {
                class,
                path: format!("{dev_dir}/{name}"),
                vid,
                pid,
                product,
                manufacturer,
            });
        }
        out
    }
}

#[cfg(target_os = "linux")]
impl Os for LinuxOs {
    // [@ANCHOR: relay_broker_linux_peer_credentials]
    fn peer_credentials(&self, socket: BorrowedFd<'_>) -> io::Result<Peer> {
        socket_peer(socket)
    }

    // [@ANCHOR: relay_broker_linux_node_kind]
    fn node_kind(&self, path: &Path) -> NodeKind {
        match lstat(path) {
            Ok(st) => kind_of_stat(&st),
            Err(_) => NodeKind::Missing,
        }
    }

    // [@ANCHOR: relay_broker_linux_open_device]
    fn open_device(&self, path: &Path, read_only: bool) -> io::Result<OwnedFd> {
        let access = if read_only {
            OFlag::O_RDONLY
        } else {
            OFlag::O_RDWR
        };
        // O_NONBLOCK so an open of a tty without carrier returns at once; cleared afterwards so
        // the worker receives an ordinary blocking descriptor.
        let flags =
            access | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NOCTTY | OFlag::O_NONBLOCK;
        let fd = open(path, flags, Mode::empty()).map_err(io::Error::from)?;
        fcntl(&fd, FcntlArg::F_SETFL(OFlag::empty())).map_err(io::Error::from)?;
        Ok(fd)
    }

    // [@ANCHOR: relay_broker_linux_fd_kind]
    fn fd_kind(&self, fd: BorrowedFd<'_>) -> NodeKind {
        match fstat(fd) {
            Ok(st) => kind_of_stat(&st),
            Err(_) => NodeKind::Missing,
        }
    }

    // [@ANCHOR: relay_broker_linux_usb_identity]
    fn usb_identity(&self, path: &Path) -> UsbIdentity {
        let Some(dir) = self.sysfs_dir_for(path) else {
            return UsbIdentity::NotUsb;
        };
        if !dir.exists() {
            return UsbIdentity::Unreadable;
        }
        match usb_identity_from_sysfs(&dir.join("device")) {
            Some((vid, pid, product, _manufacturer)) => UsbIdentity::Usb(vid, pid, product),
            None => UsbIdentity::NotUsb,
        }
    }

    // [@ANCHOR: relay_broker_linux_list_devices]
    fn list_devices(&self) -> Vec<DeviceDescriptor> {
        let mut out = self.scan_class(DeviceClass::Serial, "class/tty", "/dev", |n| {
            n.starts_with("ttyUSB") || n.starts_with("ttyACM") || n.starts_with("ttyS")
        });
        out.extend(
            self.scan_class(DeviceClass::Audio, "class/sound", "/dev/snd", |n| {
                n.starts_with("pcmC") || n.starts_with("controlC")
            }),
        );
        out
    }

    // [@ANCHOR: relay_broker_linux_username]
    fn username(&self, uid: u32) -> Option<String> {
        nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(uid))
            .ok()
            .flatten()
            .map(|u| u.name)
    }

    // [@ANCHOR: relay_broker_linux_groups_of]
    fn groups_of(&self, user: &str) -> Vec<String> {
        let Ok(text) = fs::read_to_string(&self.group_file) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|line| {
                let mut f = line.split(':');
                let name = f.next()?;
                let members = f.nth(2)?;
                members
                    .split(',')
                    .any(|m| m == user)
                    .then(|| name.to_string())
            })
            .collect()
    }

    // [@ANCHOR: relay_broker_linux_add_to_group]
    fn add_to_group(&self, user: &str, group: &str) -> io::Result<()> {
        // A fixed program with a fixed argv, no shell. Both names were validated upstream: the
        // group is one of the closed `Group` set and the user came from the UID lookup.
        let status = std::process::Command::new("/usr/sbin/gpasswd")
            .arg("-a")
            .arg(user)
            .arg(group)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("gpasswd exited with {status}")))
        }
    }

    // [@ANCHOR: relay_broker_linux_bind_udp]
    /// Binds a UDP socket on every address (dual stack when the kernel has IPv6) and returns the descriptor.
    fn bind_udp(&self, port: u16) -> io::Result<OwnedFd> {
        bind_udp_dual_or_v4(port, bind_udp_v6)
    }

    // [@ANCHOR: relay_broker_linux_bind_dhcp_client]
    /// Binds IPv4 UDP 68 with broadcast allowed and the socket tied to `interface`, so only that interface's DHCP traffic reaches the relay.
    fn bind_dhcp_client(&self, interface: &str) -> io::Result<OwnedFd> {
        use nix::sys::socket::{
            bind, setsockopt, socket, AddressFamily, SockFlag, SockType, SockaddrIn,
        };
        let fd = socket(
            AddressFamily::Inet,
            SockType::Datagram,
            SockFlag::SOCK_CLOEXEC,
            None,
        )
        .map_err(io::Error::from)?;
        setsockopt(
            &fd,
            sockopt::BindToDevice,
            &std::ffi::OsString::from(interface),
        )
        .map_err(io::Error::from)?;
        setsockopt(&fd, sockopt::Broadcast, &true).map_err(io::Error::from)?;
        let addr = SockaddrIn::from(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::UNSPECIFIED,
            68,
        ));
        bind(std::os::fd::AsRawFd::as_raw_fd(&fd), &addr).map_err(io::Error::from)?;
        Ok(fd)
    }

    fn hub_start(
        &self,
        hostapd_conf: &str,
        dnsmasq_conf: &str,
        interface: &str,
        address: std::net::Ipv4Addr,
    ) -> io::Result<()> {
        self.hub
            .start(hostapd_conf, dnsmasq_conf, interface, address)
    }

    fn hub_stop(&self) -> io::Result<()> {
        self.hub.stop()
    }

    fn hub_bridged_ap_start(&self, hostapd_conf: &str, interface: &str) -> io::Result<()> {
        self.hub.bridged_ap_start(hostapd_conf, interface)
    }

    fn hub_takeover_start(&self, dnsmasq_conf: &str) -> io::Result<()> {
        self.hub.takeover_start(dnsmasq_conf)
    }

    fn hub_takeover_stop(&self) -> io::Result<()> {
        self.hub.takeover_stop()
    }

    fn hub_status(&self) -> (bool, bool) {
        self.hub.status()
    }

    // [@ANCHOR: relay_broker_linux_update_package]
    fn update_package(&self) -> io::Result<()> {
        // The broker holds no right to run a package manager. It leaves a request file; a root-owned path unit shipped in the
        // package notices it and runs the one fixed upgrade command. Nothing from the caller reaches that command.
        fs::write(&self.update_request, b"")
    }

    // [@ANCHOR: relay_broker_linux_poweroff]
    fn poweroff(&self) -> io::Result<()> {
        // Like the package update: a request file, a root-owned path unit runs the one fixed `systemctl poweroff`. Nothing from the caller.
        fs::write(&self.poweroff_request, b"")
    }

    fn system_time_unix_secs(&self) -> u64 {
        LinuxOs::wall_clock_secs()
    }

    fn set_system_time(&self, unix_secs: u64) -> io::Result<()> {
        let secs = i64::try_from(unix_secs).map_err(io::Error::other)?;
        nix::time::clock_settime(
            nix::time::ClockId::CLOCK_REALTIME,
            nix::sys::time::TimeSpec::new(secs, 0),
        )
        .map_err(io::Error::from)
    }
}

#[cfg(target_os = "linux")]
impl LinuxOs {
    // [@ANCHOR: relay_broker_os_system_time]
    /// The wall clock now, Unix seconds (0 if the clock is before 1970).
    fn wall_clock_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    // Tests [@ANCHOR: os_usb_identity_enum]
    // Tests [@ANCHOR: os_peer_struct]
    // Tests [@ANCHOR: os_node_kind_enum]
    // Tests [@ANCHOR: os_linux_os_struct]
    use super::*;
    use std::os::fd::AsFd;

    // Tests [@ANCHOR: relay_broker_linux_bind_dhcp_client]
    #[test]
    fn the_dhcp_client_socket_fails_cleanly_for_a_missing_interface() {
        // Port 68 is privileged and the interface is absent: either way the call returns an error, never a wildcard socket.
        assert!(LinuxOs::default().bind_dhcp_client("nonexistent0").is_err());
    }

    // Tests [@ANCHOR: relay_broker_bind_udp_dual_or_v4]
    // Tests [@ANCHOR: relay_broker_bind_udp_v6]
    #[test]
    fn a_failed_ipv6_bind_falls_back_to_ipv4_and_other_errors_do_not() {
        let no_v6 = |_p: u16| Err(io::Error::from(nix::errno::Errno::EAFNOSUPPORT));
        let fd = super::bind_udp_dual_or_v4(0, no_v6).expect("IPv4 fallback");
        let socket = std::net::UdpSocket::from(fd);
        assert!(socket.local_addr().unwrap().is_ipv4());
        // Where the host has IPv6 the real dual-stack bind works; where it has none it fails with EAFNOSUPPORT.
        match super::bind_udp_v6(0) {
            Ok(_) => {}
            Err(e) => assert_eq!(
                e.raw_os_error(),
                Some(nix::errno::Errno::EAFNOSUPPORT as i32)
            ),
        }
        let denied = |_p: u16| Err(io::Error::from(nix::errno::Errno::EACCES));
        let err = super::bind_udp_dual_or_v4(0, denied).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(nix::errno::Errno::EACCES as i32));
    }

    // Tests [@ANCHOR: relay_broker_linux_bind_udp]
    #[test]
    fn a_bound_udp_descriptor_is_a_real_socket_on_the_port_and_the_port_is_then_taken() {
        let fd = LinuxOs::default()
            .bind_udp(0)
            .expect("bind an ephemeral port");
        let socket = std::net::UdpSocket::from(fd);
        let port = socket.local_addr().expect("local address").port();
        assert_ne!(port, 0);
        assert!(
            LinuxOs::default().bind_udp(port).is_err(),
            "a port in use is refused, not shared"
        );
    }

    fn temp_dir(tag: &str) -> crate::testdir::TestDir {
        crate::testdir::TestDir::new(&format!("os_{tag}"))
    }

    /// A sysfs tree with one USB serial port, one virtual console, and one USB sound card.
    fn fake_sysfs(root: &Path) {
        let usb = root.join("devices/usb1/1-1");
        fs::create_dir_all(usb.join("1-1:1.0/ttyUSB0")).unwrap();
        fs::write(usb.join("idVendor"), "08bb\n").unwrap();
        fs::write(usb.join("idProduct"), "29c0\n").unwrap();
        fs::write(usb.join("product"), "VNWA\n").unwrap();
        fs::write(usb.join("manufacturer"), "DG8SAQ\n").unwrap();
        fs::create_dir_all(root.join("class/tty/ttyUSB0")).unwrap();
        std::os::unix::fs::symlink(usb.join("1-1:1.0"), root.join("class/tty/ttyUSB0/device"))
            .unwrap();
        fs::create_dir_all(root.join("class/tty/tty0")).unwrap();
        fs::create_dir_all(root.join("class/sound/pcmC1D0c")).unwrap();
        std::os::unix::fs::symlink(&usb, root.join("class/sound/pcmC1D0c/device")).unwrap();
        fs::create_dir_all(root.join("class/sound/timer")).unwrap();
    }

    // Tests [@ANCHOR: relay_broker_linux_list_devices]
    // Tests [@ANCHOR: relay_broker_linux_scan_class]
    // Tests [@ANCHOR: relay_broker_linux_usb_identity]
    // Tests [@ANCHOR: relay_broker_linux_sysfs_dir_for]
    // Tests [@ANCHOR: relay_broker_usb_identity_from_sysfs]
    // Tests [@ANCHOR: relay_broker_read_hex_u16]
    #[test]
    fn sysfs_enumeration_reads_usb_ids_through_the_device_link() {
        let root = temp_dir("sysfs");
        fake_sysfs(&root);
        let os = LinuxOs {
            sysfs_root: root.to_path_buf(),
            group_file: root.join("group"),
            ..LinuxOs::default()
        };
        let devs = os.list_devices();
        assert_eq!(devs.len(), 2, "{devs:?}");
        assert_eq!(devs[0].path, "/dev/ttyUSB0");
        assert_eq!((devs[0].vid, devs[0].pid), (0x08bb, 0x29c0));
        assert_eq!(devs[0].product, "VNWA");
        assert_eq!(devs[0].manufacturer, "DG8SAQ");
        assert_eq!(devs[1].path, "/dev/snd/pcmC1D0c");
        assert_eq!(devs[1].class, DeviceClass::Audio);
        assert_eq!(
            os.usb_identity(Path::new("/dev/ttyUSB0")),
            UsbIdentity::Usb(0x08bb, 0x29c0, "VNWA".to_string())
        );
        assert!(matches!(
            os.usb_identity(Path::new("/dev/snd/pcmC1D0c")),
            UsbIdentity::Usb(0x08bb, ..)
        ));
        // Readable and not USB, or a name sysfs has no class directory for: not USB.
        assert_eq!(os.usb_identity(Path::new("/dev/tty0")), UsbIdentity::NotUsb);
        assert_eq!(os.usb_identity(Path::new("/dev/sda")), UsbIdentity::NotUsb);
        assert_eq!(
            os.usb_identity(Path::new("/etc/passwd")),
            UsbIdentity::NotUsb
        );
        // A tty or sound node whose sysfs entry is missing: unreadable, not "not USB".
        assert_eq!(
            os.usb_identity(Path::new("/dev/ttyUSB9")),
            UsbIdentity::Unreadable
        );
        assert_eq!(
            os.usb_identity(Path::new("/dev/snd/pcmC9D0c")),
            UsbIdentity::Unreadable
        );
        assert_eq!(read_hex_u16(&root.join("missing")), None);
    }

    // Tests [@ANCHOR: relay_broker_linux_groups_of]
    // Tests [@ANCHOR: relay_broker_linux_username]
    #[test]
    fn group_membership_is_read_from_the_group_file() {
        let root = temp_dir("group");
        fs::write(
            root.join("group"),
            "root:x:0:\ndialout:x:20:ham,other\naudio:x:29:other\nsham:x:30:hamster\n",
        )
        .unwrap();
        let os = LinuxOs {
            sysfs_root: root.to_path_buf(),
            group_file: root.join("group"),
            ..LinuxOs::default()
        };
        assert_eq!(os.groups_of("ham"), vec!["dialout".to_string()]);
        assert_eq!(os.groups_of("nobody_here"), Vec::<String>::new());
        let me = nix::unistd::getuid().as_raw();
        assert!(os.username(me).is_some());
    }

    // Tests [@ANCHOR: relay_broker_linux_node_kind]
    // Tests [@ANCHOR: relay_broker_linux_fd_kind]
    // Tests [@ANCHOR: relay_broker_linux_open_device]
    // Tests [@ANCHOR: relay_broker_kind_of_mode]
    // Tests [@ANCHOR: relay_broker_linux_peer_credentials]
    #[test]
    fn real_nodes_are_classified_and_dev_null_opens_without_root() {
        let os = LinuxOs::default();
        assert_eq!(
            os.node_kind(Path::new("/dev/null")),
            NodeKind::Char { major: 1, minor: 3 }
        );
        assert_eq!(os.node_kind(Path::new("/dev")), NodeKind::Dir);
        assert_eq!(
            os.node_kind(Path::new("/dev/does-not-exist")),
            NodeKind::Missing
        );
        assert_eq!(os.node_kind(Path::new("/etc/hostname")), NodeKind::Other);
        assert_eq!(kind_of_mode(0o060000, 0), NodeKind::Block);
        assert_eq!(kind_of_mode(0o120000, 0), NodeKind::Symlink);
        let fd = os.open_device(Path::new("/dev/null"), false).unwrap();
        assert_eq!(
            os.fd_kind(fd.as_fd()),
            NodeKind::Char { major: 1, minor: 3 }
        );
        assert!(
            os.open_device(Path::new("/dev/stdin"), true).is_err(),
            "symlink refused by O_NOFOLLOW"
        );
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let peer = os.peer_credentials(a.as_fd()).unwrap();
        assert_eq!(peer.uid, nix::unistd::getuid().as_raw());
        assert_eq!(peer.pid, std::process::id() as i32);
    }

    // Tests [@ANCHOR: relay_broker_linux_update_package]
    #[test]
    fn update_package_leaves_a_request_file_and_runs_no_program() {
        let root = temp_dir("update");
        let os = LinuxOs {
            update_request: root.join("update-requested"),
            ..LinuxOs::default()
        };
        assert!(!os.update_request.exists());
        os.update_package().unwrap();
        assert!(os.update_request.exists());
        os.update_package().unwrap(); // a second request while one is pending is fine
    }

    // Tests [@ANCHOR: relay_broker_linux_poweroff]
    #[test]
    fn poweroff_leaves_a_request_file_and_runs_no_program() {
        let root = temp_dir("poweroff");
        let os = LinuxOs {
            poweroff_request: root.join("poweroff-requested"),
            ..LinuxOs::default()
        };
        assert!(!os.poweroff_request.exists());
        os.poweroff().unwrap();
        assert!(os.poweroff_request.exists());
    }

    // Tests [@ANCHOR: relay_broker_linux_add_to_group]
    #[test]
    fn add_to_group_as_an_ordinary_user_fails_without_running_a_shell() {
        // Unprivileged: gpasswd refuses (or is absent). Either way the call returns an error
        // and nothing changes. The success path needs root and is covered only by review.
        let os = LinuxOs::default();
        assert!(os
            .add_to_group("nobody", "nogroup-relay-broker-test")
            .is_err());
    }

    #[test]
    fn a_udp_socket_is_bound_and_a_second_bind_of_the_same_port_is_refused() {
        let os = LinuxOs::default();
        let first = os.bind_udp(0).unwrap();
        let addr = nix::sys::socket::getsockname::<nix::sys::socket::SockaddrStorage>(
            std::os::fd::AsRawFd::as_raw_fd(&first),
        )
        .unwrap();
        let port = addr
            .as_sockaddr_in6()
            .map(|a| a.port())
            .or_else(|| addr.as_sockaddr_in().map(|a| a.port()))
            .unwrap();
        assert!(port != 0);
        assert!(os.bind_udp(port).is_err());
    }
}
