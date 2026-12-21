use crate::feed::{Asset, Release};
use crate::package::Package;
use crate::version::{Kind, Version};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    #[default]
    Stable,
    Beta,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub notes: String,
    pub package: Package,
    pub asset: Asset,
    pub manifest: Asset,
}

fn kind_of(release: &Release, version: &Version) -> Kind {
    if release.prerelease && version.kind == Kind::Stable {
        Kind::Beta
    } else {
        version.kind
    }
}

fn visible(channel: Channel, kind: Kind) -> bool {
    match kind {
        Kind::Stable => true,
        Kind::Beta => channel == Channel::Beta,
        Kind::Dev => false,
    }
}

pub(crate) fn select(
    releases: &[Release],
    current: &Version,
    channel: Channel,
    skipped: Option<&str>,
    package: Package,
) -> Option<Offer> {
    if current.kind == Kind::Dev {
        return None;
    }
    let skipped = skipped.and_then(Version::parse);
    let mut best: Option<Offer> = None;
    for release in releases {
        if release.draft {
            continue;
        }
        let Some(version) = Version::parse(&release.tag_name) else {
            continue;
        };
        if !visible(channel, kind_of(release, &version)) || Some(version) == skipped {
            continue;
        }
        if version <= *current || best.as_ref().is_some_and(|offer| version <= offer.version) {
            continue;
        }
        let (Some(asset), Some(manifest)) = (
            release.asset(&package.asset(&version)),
            release.asset(&package.manifest(&version)),
        ) else {
            tracing::info!(
                "{} has no {package:?} download yet, skipping it",
                release.tag_name
            );
            continue;
        };
        best = Some(Offer {
            version,
            notes: release.body.clone().unwrap_or_default().trim().to_string(),
            package,
            asset: asset.clone(),
            manifest: manifest.clone(),
        });
    }
    best
}
