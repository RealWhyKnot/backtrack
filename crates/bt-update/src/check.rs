use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use bt_num::saturate;

use crate::feed::{FEED_LIMIT, parse_feed, url_allowed};
use crate::manifest::{Expected, MANIFEST_LIMIT, parse_integrity};
use crate::package::Package;
use crate::select::{Channel, Offer, select};
use crate::staging::Staging;
use crate::version::{Kind, Version};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    NotFound,
    Offline(String),
    Failed(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::NotFound => fmt.write_str("not found"),
            NetError::Offline(error) | NetError::Failed(error) => fmt.write_str(error),
        }
    }
}

pub trait Transport {
    fn get(&self, url: &str, limit: u64, sink: &mut dyn Write) -> Result<u64, NetError>;
}

pub trait Digest {
    fn update(&mut self, data: &[u8]);
    fn finish_hex(&mut self) -> String;
}

pub(crate) type NewDigest<'factory> = &'factory dyn Fn() -> Box<dyn Digest>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub feed: String,
    pub current: String,
    pub channel: Channel,
    pub skipped: Option<String>,
    pub package: Option<Package>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    NotUpdatable,
    UpToDate,
    Unreachable(String),
    Failed(String),
    Available(Offer),
}

pub fn find(net: &dyn Transport, request: &Request) -> Outcome {
    let current = match Version::parse(&request.current) {
        Some(parsed) if parsed.kind != Kind::Dev => parsed,
        _ => return Outcome::NotUpdatable,
    };
    let Some(package) = request.package else {
        return Outcome::NotUpdatable;
    };
    if !url_allowed(&request.feed) {
        return Outcome::Failed(format!("the update address {} isn't allowed", request.feed));
    }
    let mut body = Vec::new();
    match net.get(&request.feed, FEED_LIMIT, &mut body) {
        Ok(_) => {}
        Err(NetError::NotFound) => return Outcome::UpToDate,
        Err(NetError::Offline(error)) => return Outcome::Unreachable(error),
        Err(NetError::Failed(error)) => return Outcome::Failed(error),
    }
    let text = String::from_utf8_lossy(&body);
    let releases = match parse_feed(&text) {
        Ok(releases) => releases,
        Err(error) => return Outcome::Failed(error),
    };
    match select(
        &releases,
        &current,
        request.channel,
        request.skipped.as_deref(),
        package,
    ) {
        None => Outcome::UpToDate,
        Some(offer) if !url_allowed(&offer.asset.browser_download_url) => Outcome::Failed(format!(
            "the download address {} isn't allowed",
            offer.asset.browser_download_url
        )),
        Some(offer) if !url_allowed(&offer.manifest.browser_download_url) => {
            Outcome::Failed(format!(
                "the checksum address {} isn't allowed",
                offer.manifest.browser_download_url
            ))
        }
        Some(offer) => Outcome::Available(offer),
    }
}

struct Hashing<'digest, Writer: Write> {
    inner: Writer,
    digest: &'digest mut dyn Digest,
    written: u64,
}

impl<Writer: Write> Write for Hashing<'_, Writer> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let count = self.inner.write(buf)?;
        self.digest.update(&buf[..count]);
        self.written += saturate::<u64, _>(count);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

pub(crate) fn file_matches(path: &Path, expected: &Expected, new_digest: NewDigest) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    if file.metadata().map(|meta| meta.len()).ok() != Some(expected.size) {
        return false;
    }
    let mut digest = new_digest();
    let mut sink = Hashing {
        inner: std::io::sink(),
        digest: digest.as_mut(),
        written: 0,
    };
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
    if std::io::copy(&mut reader, &mut sink).is_err() {
        return false;
    }
    digest.finish_hex() == expected.sha256
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub file: PathBuf,
    pub expected: Expected,
}

pub fn verify(file: &Path, expected: &Expected, new_digest: NewDigest) -> Result<(), String> {
    if file_matches(file, expected, new_digest) {
        return Ok(());
    }
    let name = file.file_name().map_or_else(
        || file.display().to_string(),
        |file_name| file_name.to_string_lossy().into_owned(),
    );
    Err(format!(
        "{name} is missing or changed since it was downloaded. Check for updates to get it again."
    ))
}

pub fn fetch(
    net: &dyn Transport,
    new_digest: NewDigest,
    offer: &Offer,
    staging: &Staging,
) -> Result<Staged, String> {
    let mut manifest = Vec::new();
    net.get(
        &offer.manifest.browser_download_url,
        MANIFEST_LIMIT,
        &mut manifest,
    )
    .map_err(|error| format!("couldn't download {}: {error}", offer.manifest.name))?;
    let expected = parse_integrity(&String::from_utf8_lossy(&manifest), &offer.asset.name)?;
    if offer.asset.size != 0 && offer.asset.size != expected.size {
        return Err(format!(
            "{} is {} bytes in the release but {} in its checksum list",
            offer.asset.name, offer.asset.size, expected.size
        ));
    }
    let target = staging.file(&offer.version, &offer.asset.name);
    if file_matches(&target, &expected, new_digest) {
        return Ok(Staged {
            file: target,
            expected,
        });
    }
    let _ = std::fs::remove_file(&target);
    let partial = staging.partial(&offer.version, &offer.asset.name);
    let result = download(net, new_digest, offer, &expected, &partial).and_then(|()| {
        std::fs::rename(&partial, &target)
            .map_err(|error| format!("Couldn't move {} into place: {error}", partial.display()))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
        let _ = std::fs::remove_file(&target);
        if let Some(dir) = target.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    result.map(|()| Staged {
        file: target,
        expected,
    })
}

fn download(
    net: &dyn Transport,
    new_digest: NewDigest,
    offer: &Offer,
    expected: &Expected,
    partial: &Path,
) -> Result<(), String> {
    if let Some(dir) = partial.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("Couldn't create {}: {error}", dir.display()))?;
    }
    let file = File::create(partial)
        .map_err(|error| format!("Couldn't create {}: {error}", partial.display()))?;
    let mut digest = new_digest();
    let mut sink = Hashing {
        inner: BufWriter::with_capacity(64 * 1024, file),
        digest: digest.as_mut(),
        written: 0,
    };
    net.get(&offer.asset.browser_download_url, expected.size, &mut sink)
        .map_err(|error| format!("couldn't download {}: {error}", offer.asset.name))?;
    sink.flush()
        .map_err(|error| format!("Couldn't write {}: {error}", partial.display()))?;
    let written = sink.written;
    drop(sink);
    if written != expected.size {
        return Err(format!(
            "{} is {written} bytes but should be {}",
            offer.asset.name, expected.size
        ));
    }
    let actual = digest.finish_hex();
    if actual != expected.sha256 {
        return Err(format!("{} doesn't match its checksum", offer.asset.name));
    }
    Ok(())
}
