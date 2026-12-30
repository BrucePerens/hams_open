//! The nginx side: one `quac_serve` directive, and one thread in the first worker that owns the UDP socket.

use ham_quac::peer::{Identity, Server};
use ham_quac::trust::Trust;
use ham_quac::udp;
use ngx::core::NGX_CONF_ERROR;
use ngx::ffi::*;
use ngx::{ngx_conf_log_error, ngx_modules, ngx_string};
use std::ffi::{c_char, c_void};
use std::net::{SocketAddr, UdpSocket};
use std::ptr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

// [@ANCHOR: ham_quac_nginx_config]
struct Config {
    listen: SocketAddr,
    name: String,
    upstream: SocketAddr,
    identity: Identity,
    trust: Trust,
}

/// Read by the master from the configuration; a worker gets its copy by `fork`.
static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

fn config() -> std::sync::MutexGuard<'static, Option<Config>> {
    CONFIG.lock().unwrap_or_else(PoisonError::into_inner)
}

// [@ANCHOR: quac_nginx_words]
/// The words of the directive being read, without its name, with the file names made absolute as nginx does.
///
/// # Safety
/// `cf` is the configuration nginx passed to the directive handler.
unsafe fn words(cf: *mut ngx_conf_t) -> Option<Vec<String>> {
    let args = (*(*cf).args).elts.cast::<ngx_str_t>();
    let mut out = Vec::new();
    for i in 1..(*(*cf).args).nelts {
        let mut word = *args.add(i);
        // CERT, KEY, CA and CRL are files
        if matches!(i, 3..=5 | 7) && ngx_conf_full_name((*cf).cycle, &mut word, 1) != 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(word.data, word.len);
        out.push(String::from_utf8(bytes.to_vec()).ok()?);
    }
    Some(out)
}

// [@ANCHOR: quac_nginx_read]
fn read(words: &[String]) -> Result<Config, String> {
    let [listen, name, cert, key, ca, upstream, rest @ ..] = words else {
        return Err("too few words".into());
    };
    let address = |a: &String| {
        a.parse::<SocketAddr>()
            .map_err(|_| format!("{a}: not an address:port"))
    };
    let (identity, trust) = udp::identity(cert, key, ca, rest.first().map(String::as_str))?;
    Ok(Config {
        listen: address(listen)?,
        name: name.clone(),
        upstream: address(upstream)?,
        identity,
        trust,
    })
}

// [@ANCHOR: quac_nginx_directive]
/// `quac_serve LISTEN NAME CERT KEY CA HTTP [CRL];`
unsafe extern "C" fn quac_serve(
    cf: *mut ngx_conf_t,
    _cmd: *mut ngx_command_t,
    _conf: *mut c_void,
) -> *mut c_char {
    let mut held = config();
    if held.is_some() {
        return c"is duplicate".as_ptr().cast_mut();
    }
    let read = words(cf)
        .ok_or_else(|| "unreadable words".to_string())
        .and_then(|w| read(&w));
    match read {
        Ok(c) => {
            *held = Some(c);
            ptr::null_mut()
        }
        Err(e) => {
            ngx_conf_log_error!(NGX_LOG_EMERG, cf, "quac_serve: {e}");
            NGX_CONF_ERROR
        }
    }
}

/// Before the configuration is read, at start and at each reload.
unsafe extern "C" fn preconfiguration(_cf: *mut ngx_conf_t) -> ngx_int_t {
    *config() = None;
    0
}

// [@ANCHOR: quac_nginx_serve]
fn serve(c: Config) {
    let mut complained = false;
    // at a reload the old worker holds the port until it exits
    let socket = loop {
        match UdpSocket::bind(c.listen) {
            Ok(s) => break s,
            Err(e) if !complained => {
                complained = true;
                eprintln!("quac: {}: {e}; trying again", c.listen);
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let (upstream, host) = (c.upstream, c.name.clone());
    let mut server = Server::new(
        c.identity,
        c.trust,
        &[&c.name],
        udp::unix_now(),
        move |request| crate::answer(upstream, &host, request),
    );
    udp::serve(&mut server, &socket)
}

// [@ANCHOR: quac_nginx_start]
/// Start the QUAC thread in the first worker (or in the one process when there is no master).
unsafe extern "C" fn init_process(_cycle: *mut ngx_cycle_t) -> ngx_int_t {
    let process = ngx_process as u32;
    if process != NGX_PROCESS_SINGLE && (process != NGX_PROCESS_WORKER || ngx_worker != 0) {
        return 0;
    }
    let Some(c) = config().take() else {
        return 0;
    };
    // nginx's signals must reach its own thread: the new thread inherits a mask that blocks all
    let mut all: libc::sigset_t = std::mem::zeroed();
    let mut before: libc::sigset_t = std::mem::zeroed();
    libc::sigfillset(&mut all);
    libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
    let spawned = std::thread::Builder::new()
        .name("quac".into())
        .spawn(move || serve(c));
    libc::pthread_sigmask(libc::SIG_SETMASK, &before, ptr::null_mut());
    match spawned {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("quac: thread: {e}");
            -1
        }
    }
}

static mut COMMANDS: [ngx_command_t; 2] = [
    ngx_command_t {
        name: ngx_string!("quac_serve"),
        type_: (NGX_HTTP_MAIN_CONF | NGX_CONF_TAKE6 | NGX_CONF_TAKE7) as ngx_uint_t,
        set: Some(quac_serve),
        conf: 0,
        offset: 0,
        post: ptr::null_mut(),
    },
    ngx_command_t::empty(),
];

static CONTEXT: ngx_http_module_t = ngx_http_module_t {
    preconfiguration: Some(preconfiguration),
    postconfiguration: None,
    create_main_conf: None,
    init_main_conf: None,
    create_srv_conf: None,
    merge_srv_conf: None,
    create_loc_conf: None,
    merge_loc_conf: None,
};

/// The module nginx loads.
#[no_mangle]
#[allow(non_upper_case_globals)]
pub static mut ham_quac_module: ngx_module_t = ngx_module_t {
    ctx: ptr::addr_of!(CONTEXT).cast_mut().cast(),
    commands: ptr::addr_of_mut!(COMMANDS).cast(),
    type_: NGX_HTTP_MODULE as ngx_uint_t,
    init_process: Some(init_process),
    ..ngx_module_t::default()
};

ngx_modules!(ham_quac_module);
