//! Downloads into the cache folder. A finished file is kept, so running
//! setup again (after a failure, Ctrl-C or an update of xuexi that needs
//! a rebuild) does not fetch it twice. Each file's name starts with a hash of
//! its URL, so a source pinned to a new version is fetched again.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

use super::sources::Source;
use crate::error::{Result, err};

pub fn agent() -> Agent {
    Agent::config_builder()
        // The system's certificates, so a distribution's CA setup is honoured.
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        // Every source is https; a redirect to plain http is refused.
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(20)))
        // A stalled transfer fails instead of hanging forever. This limits each read, not the
        // whole download, so a slow but steady connection still gets the 35 MB files.
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(concat!("xuexi/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn host(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(url)
}

/// Where downloads go, and whether files already there are fetched again.
pub struct Cache {
    pub agent: Agent,
    pub dir: PathBuf,
    /// Fetch every file again (`setup --update`), replacing the cached copy only once the new one is complete.
    pub fresh: bool,
}

/// The file name a source is cached under.
pub fn cached_name(src: &Source) -> String {
    // FNV-1a: small, and stable across Rust versions (unlike `DefaultHasher`).
    let hash = src.url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{:08x}-{}", hash as u32, src.file)
}

/// The message for a failed connection. Most failures mean the computer is offline.
fn connect_error(host: &str, e: ureq::Error) -> crate::error::Error {
    let offline = "\nCheck that this computer is connected to the internet, then retry.";
    match e {
        ureq::Error::StatusCode(code) => err(format!("{host} answered with HTTP error {code}. Try again later.")),
        ureq::Error::HostNotFound => err(format!("{host} could not be found.{offline}")),
        ureq::Error::Io(io) => err(format!(
            "{host} could not be reached: {}.{offline}",
            crate::error::without_os_code(&io.to_string()).to_lowercase()
        )),
        ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed => {
            err(format!("{host} did not answer in time.{offline}"))
        }
        other => err(format!("{host} did not answer ({other}).{offline}")),
    }
}

/// Downloads `src` into the cache unless it is already there. `progress` gets
/// the bytes received so far and the total, when the server says it.
pub fn fetch(cache: &Cache, src: &Source, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    let dir = &cache.dir;
    let path = dir.join(cached_name(src));
    if path.is_file() && !cache.fresh {
        return Ok(path);
    }
    fs::create_dir_all(dir)?;
    let host = host(src.url);
    let response = cache.agent.get(src.url).call().map_err(|e| connect_error(host, e))?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if total.is_some_and(|t| t > src.max_bytes) {
        return Err(err(format!("{host} sent a file larger than expected; refusing it.")));
    }
    let part = dir.join(format!("{}.part", cached_name(src)));
    let mut out = File::create(&part)?;
    let mut body = response.into_body().into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| {
            err(format!(
                "{host} stopped sending: {}.\nCheck the internet connection, then retry.",
                crate::error::without_os_code(&e.to_string())
            ))
        })?;
        if n == 0 {
            break;
        }
        received += n as u64;
        if received > src.max_bytes {
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(err(format!("{host} sent a file larger than expected; refusing it.")));
        }
        out.write_all(&buf[..n])?;
        progress(received, total);
    }
    if total.is_some_and(|t| t != received) {
        return Err(err(format!("{host} stopped sending before the end of the file.")));
    }
    out.sync_all()?;
    fs::rename(&part, &path)?;
    Ok(path)
}
