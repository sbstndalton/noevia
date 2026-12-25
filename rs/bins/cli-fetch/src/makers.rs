//! What each maker publishes about its newest version, and what of it is believed. The addresses are fixed; what an
//! answer says is only ever compared with them.

use crate::net::{Answer, Get};
use crate::sigstore::{self, CODEX};
use crate::{pgp, Refused};
use cli_runner_proto::look::Version;
use cli_runner_proto::Cli;
use serde::Deserialize;
use std::collections::BTreeMap;

const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases";
const CODEX_RELEASES: &str = "https://github.com/openai/codex/releases";
/// Where GitHub sends a download of this repository (its number is in the path).
const CODEX_ASSETS: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/965415649/";
const AGY: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json";
const AGY_ARCHIVES: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/";

/// A version its maker offers now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub version: Version,
    /// The program's checksum, as signed (agy: as given).
    pub digest: String,
    /// Whether the maker's signature on it was checked. Google signs nothing.
    pub signed: bool,
}

/// Looks at one maker.
pub async fn look(cli: Cli, net: &impl Get) -> Result<Found, Refused> {
    match cli {
        Cli::Claude => claude(net).await,
        Cli::Codex => codex(net).await,
        Cli::Agy => agy(net).await,
        Cli::Freebuff => Err(Refused("no_address")),
    }
}

/// Anthropic: `latest` is one unsigned line. It only says which signed manifest to read, and the version in that one
/// must be the same.
async fn claude(net: &impl Get) -> Result<Found, Refused> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
        platforms: BTreeMap<String, Platform>,
    }
    #[derive(Deserialize)]
    struct Platform {
        checksum: String,
    }
    let latest = body(net, &format!("{CLAUDE}/latest")).await?;
    let version = std::str::from_utf8(&latest)
        .ok()
        .and_then(|t| Version::parse(t.trim()))
        .ok_or(Refused("version_unreadable"))?;
    let address = format!("{CLAUDE}/{version}/manifest.json");
    let manifest = body(net, &address).await?;
    let signature = body(net, &format!("{address}.sig")).await?;
    pgp::verify(&manifest, &signature)?;
    let m: Manifest =
        serde_json::from_slice(&manifest).map_err(|_| Refused("manifest_unreadable"))?;
    if Version::parse(&m.version) != Some(version) {
        return Err(Refused("signed_version_differs"));
    }
    let checksum = m.platforms.get("linux-x64").map(|p| p.checksum.clone());
    Ok(Found {
        version,
        digest: checksum
            .filter(|c| is_hex(c, 64))
            .ok_or(Refused("manifest_unreadable"))?,
        signed: true,
    })
}

/// OpenAI: GitHub's "latest release" is a redirect to its tag; the sigstore file of that release must be signed for that
/// tag by the release workflow of openai/codex.
async fn codex(net: &impl Get) -> Result<Found, Refused> {
    let to = moved(net, &format!("{CODEX_RELEASES}/latest")).await?;
    let version = to
        .strip_prefix(CODEX_RELEASES)
        .and_then(|t| t.strip_prefix("/tag/"))
        .and_then(|t| t.strip_prefix(CODEX.tag))
        .and_then(Version::parse)
        .ok_or(Refused("version_unreadable"))?;
    let tag = CODEX.tag;
    let file = format!(
        "{CODEX_RELEASES}/download/{tag}{version}/codex-x86_64-unknown-linux-musl.sigstore"
    );
    let at = moved(net, &file).await?;
    if !at.starts_with(CODEX_ASSETS) {
        return Err(Refused("sent_elsewhere"));
    }
    let digest = sigstore::verify(&body(net, &at).await?, &CODEX, version)?;
    Ok(Found {
        version,
        digest,
        signed: true,
    })
}

/// Google: one file with version, address and sha512, and no signature. https and the exact place are all there is.
async fn agy(net: &impl Get) -> Result<Found, Refused> {
    #[derive(Deserialize)]
    struct File {
        version: String,
        url: String,
        sha512: String,
    }
    let file: File = serde_json::from_slice(&body(net, AGY).await?)
        .map_err(|_| Refused("manifest_unreadable"))?;
    let version = Version::parse(&file.version).ok_or(Refused("version_unreadable"))?;
    let build = file
        .url
        .strip_prefix(AGY_ARCHIVES)
        .and_then(|r| r.strip_prefix(&format!("{version}-")))
        .and_then(|r| r.strip_suffix("/linux-x64/cli_linux_x64.tar.gz"));
    if !build.is_some_and(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit())) {
        return Err(Refused("sent_elsewhere"));
    }
    if !is_hex(&file.sha512, 128) {
        return Err(Refused("manifest_unreadable"));
    }
    Ok(Found {
        version,
        digest: file.sha512,
        signed: false,
    })
}

async fn body(net: &impl Get, url: &str) -> Result<Vec<u8>, Refused> {
    match net.get(url).await? {
        Answer::Body(b) => Ok(b),
        Answer::Moved(_) => Err(Refused("sent_elsewhere")),
    }
}

async fn moved(net: &impl Get, url: &str) -> Result<String, Refused> {
    match net.get(url).await? {
        Answer::Moved(to) => Ok(to),
        Answer::Body(_) => Err(Refused("version_unreadable")),
    }
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const MANIFEST: &[u8] = include_bytes!("../tests/fixtures/claude-manifest-2.1.358.json");
    const SIG: &[u8] = include_bytes!("../tests/fixtures/claude-manifest-2.1.358.json.sig");
    const SIGSTORE: &[u8] = include_bytes!("../tests/fixtures/codex-0.180.0.sigstore");
    const AGY_FILE: &[u8] = include_bytes!("../tests/fixtures/agy-1.6.4.json");
    const CODEX_FILE: &str = "https://github.com/openai/codex/releases/download/rust-v0.180.0/codex-x86_64-unknown-linux-musl.sigstore";
    const ASSET: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/965415649/a?b=c";

    /// The makers as they answered on Dec 24, 2026, with what a test changes.
    struct Makers(BTreeMap<String, Answer>);

    impl Makers {
        fn real() -> Makers {
            let b = |bytes: &[u8]| Answer::Body(bytes.to_vec());
            let to = |t: &str| Answer::Moved(t.to_owned());
            Makers(
                [
                    (format!("{CLAUDE}/latest"), b(b"2.1.358")),
                    (format!("{CLAUDE}/2.1.358/manifest.json"), b(MANIFEST)),
                    (format!("{CLAUDE}/2.1.358/manifest.json.sig"), b(SIG)),
                    (
                        format!("{CODEX_RELEASES}/latest"),
                        to("https://github.com/openai/codex/releases/tag/rust-v0.180.0"),
                    ),
                    (CODEX_FILE.to_owned(), to(ASSET)),
                    (ASSET.to_owned(), b(SIGSTORE)),
                    (AGY.to_owned(), b(AGY_FILE)),
                ]
                .into(),
            )
        }

        fn with(mut self, url: &str, body: &[u8]) -> Makers {
            self.0.insert(url.to_owned(), Answer::Body(body.to_vec()));
            self
        }

        fn sending(mut self, url: &str, to: &str) -> Makers {
            self.0.insert(url.to_owned(), Answer::Moved(to.to_owned()));
            self
        }
    }

    impl Get for Makers {
        async fn get(&self, url: &str) -> Result<Answer, Refused> {
            self.0.get(url).cloned().ok_or(Refused("no_answer"))
        }
    }

    async fn refusal(cli: Cli, makers: Makers) -> &'static str {
        look(cli, &makers).await.unwrap_err().0
    }

    #[tokio::test]
    async fn the_real_files_are_believed() {
        let m = Makers::real();
        let claude = look(Cli::Claude, &m).await.unwrap();
        assert_eq!(
            (claude.version.to_string().as_str(), claude.signed),
            ("2.1.358", true)
        );
        let codex = look(Cli::Codex, &m).await.unwrap();
        assert_eq!(
            (codex.version.to_string().as_str(), codex.signed),
            ("0.180.0", true)
        );
        let agy = look(Cli::Agy, &m).await.unwrap();
        assert_eq!(
            (agy.version.to_string().as_str(), agy.signed),
            ("1.6.4", false)
        );
    }

    #[tokio::test]
    async fn a_changed_manifest_is_refused() {
        let text = String::from_utf8(MANIFEST.to_vec()).unwrap();
        let at = format!("{CLAUDE}/2.1.358/manifest.json");
        for changed in [
            text.replace("8e28298e", "8e28298f"),
            text.replace("\"rollbackIndex\": 1", "\"rollbackIndex\": 2"),
            format!("{text} "),
        ] {
            assert_ne!(changed, text);
            let m = Makers::real().with(&at, changed.as_bytes());
            assert_eq!(refusal(Cli::Claude, m).await, "signature_wrong");
        }
        let m = Makers::real().with(&format!("{at}.sig"), b"");
        assert_eq!(refusal(Cli::Claude, m).await, "signature_unreadable");
    }

    /// `latest` names a version that does not exist, and somebody serves an old signed manifest under it.
    #[tokio::test]
    async fn the_latest_file_alone_is_not_believed() {
        let latest = format!("{CLAUDE}/latest");
        let new = Makers::real().with(&latest, b"2.1.999");
        assert_eq!(refusal(Cli::Claude, new).await, "no_answer");
        let at = format!("{CLAUDE}/2.1.999/manifest.json");
        let old = Makers::real()
            .with(&latest, b"2.1.999")
            .with(&at, MANIFEST)
            .with(&format!("{at}.sig"), SIG);
        assert_eq!(refusal(Cli::Claude, old).await, "signed_version_differs");
        for odd in ["", "2.1.358/../2.1.1", "<html>", "2.1.359-beta.1"] {
            let m = Makers::real().with(&latest, odd.as_bytes());
            assert_eq!(refusal(Cli::Claude, m).await, "version_unreadable");
        }
    }

    #[tokio::test]
    async fn codex_is_only_what_its_own_releases_page_and_signature_say() {
        let latest = format!("{CODEX_RELEASES}/latest");
        // The signed file of 0.180.0 under a newer tag.
        let newer = CODEX_FILE.replace("0.180.0", "0.181.0");
        let m = Makers::real()
            .sending(&latest, &format!("{CODEX_RELEASES}/tag/rust-v0.181.0"))
            .sending(&newer, ASSET);
        assert_eq!(refusal(Cli::Codex, m).await, "signed_by_another_workflow");
        let m = Makers::real().sending(
            &latest,
            "https://github.com/x/codex/releases/tag/rust-v0.180.0",
        );
        assert_eq!(refusal(Cli::Codex, m).await, "version_unreadable");
        let m = Makers::real().sending(
            CODEX_FILE,
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/a",
        );
        assert_eq!(refusal(Cli::Codex, m).await, "sent_elsewhere");
    }

    #[tokio::test]
    async fn agy_is_only_what_lies_in_googles_own_place() {
        let text = String::from_utf8(AGY_FILE.to_vec()).unwrap();
        for (from, to, why) in [
            (
                "storage.googleapis.com",
                "storage.example.com",
                "sent_elsewhere",
            ),
            ("antigravity-public", "someone-else", "sent_elsewhere"),
            ("\"1.6.4\"", "\"1.6.5\"", "sent_elsewhere"),
            ("\"ec58", "\"EC58", "manifest_unreadable"),
            ("\"1.6.4\"", "\"1.6\"", "version_unreadable"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text);
            let m = Makers::real().with(AGY, changed.as_bytes());
            assert_eq!(refusal(Cli::Agy, m).await, why, "{to}");
        }
    }
}
