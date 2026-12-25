//! Reads contracts/http/routes.toml at build time and writes the route ownership table the server
//! dispatches on (`$OUT_DIR/routes_gen.rs`). A malformed entry fails the build.

use serde::Deserialize;
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Doc {
    route: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    path: String,
    owner: String,
    #[serde(default)]
    methods: Vec<String>,
    #[serde(default)]
    catch_all: bool,
    #[serde(default = "yes")]
    client: bool,
    /// A transitional owner = "rust" route whose front still hands the work to a Node executor
    /// (`executor = "node"`): the front answers it, but it is not a completed port.
    #[serde(default)]
    executor: Option<String>,
    /// Retained only to reject stale deployment ownership switches explicitly (#1071).
    #[serde(default)]
    switch: Option<String>,
    /// The route's GET changes state (a one-time sign-in code is spent): HEAD is not served as
    /// GET there (sbstndalton/noevia-rs#854).
    #[serde(default)]
    get_has_effects: bool,
    /// Source file under `bins/noevia-server/src/` that dispatches this `owner = "rust"` route
    /// before `routes::native_for` (for example `"lib.rs"`).
    #[serde(default)]
    via: Option<String>,
}

/// The switches a route may name (bins/noevia-server src/routes.rs `Switches`).
const SWITCHES: &[&str] = &[];

fn yes() -> bool {
    true
}

const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

fn main() -> Result<(), Box<dyn Error>> {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let file = manifest.join("../../contracts/http/routes.toml");
    println!("cargo:rerun-if-changed={}", file.display());
    let doc: Doc = toml::from_str(&std::fs::read_to_string(&file)?)?;
    let mut out = String::from("pub static ROUTES: &[Route] = &[\n");
    let mut elsewhere = String::from("pub static ROUTES_ELSEWHERE: &[ViaRoute] = &[\n");
    let mut catch_alls = 0;
    for r in &doc.route {
        let owner = match r.owner.as_str() {
            "rust" => "Owner::Rust",
            "node" => "Owner::Node",
            other => return Err(format!("routes.toml {}: owner {other:?}", r.path).into()),
        };
        if !r.path.starts_with('/') {
            return Err(format!("routes.toml {}: path must start with /", r.path).into());
        }
        if let Some(m) = r.methods.iter().find(|m| !METHODS.contains(&m.as_str())) {
            return Err(format!("routes.toml {}: unknown method {m:?}", r.path).into());
        }
        if r.catch_all {
            catch_alls += 1;
            if r.path.starts_with("/api") {
                return Err(
                    format!("routes.toml {}: catch_all is for non-/api paths", r.path).into(),
                );
            }
        }
        let _ = r.client;
        let node_executor = match r.executor.as_deref() {
            None => false,
            Some("node") if r.owner == "rust" && !r.methods.is_empty() && !r.catch_all => true,
            Some(other) => {
                return Err(format!(
                    "routes.toml {}: executor {other:?} (only \"node\", on an owner = \"rust\" route with methods)",
                    r.path
                )
                .into())
            }
        };
        let switch = match r.switch.as_deref() {
            None => "None".to_string(),
            Some(sw) if SWITCHES.contains(&sw) => {
                if r.owner != "rust" || r.catch_all {
                    return Err(format!(
                        "routes.toml {}: a switch only gates an owner = \"rust\" route",
                        r.path
                    )
                    .into());
                }
                format!("Some({sw:?})")
            }
            Some(other) => {
                return Err(format!("routes.toml {}: unknown switch {other:?}", r.path).into())
            }
        };
        if r.get_has_effects
            && (r.catch_all || !(r.methods.is_empty() || r.methods.iter().any(|m| m == "GET")))
        {
            return Err(format!(
                "routes.toml {}: get_has_effects is for a route that answers GET",
                r.path
            )
            .into());
        }
        match r.via.as_deref() {
            None => {
                writeln!(
                    out,
                    "    Route {{ path: {:?}, owner: {owner}, methods: &{:?}, catch_all: {}, switch: {switch}, node_executor: {node_executor}, get_has_effects: {} }},",
                    r.path, r.methods, r.catch_all, r.get_has_effects
                )?;
            }
            Some(v)
                if !v.is_empty()
                    && !v.starts_with('/')
                    && !v.contains("..")
                    && r.owner == "rust"
                    && !r.catch_all =>
            {
                writeln!(
                    elsewhere,
                    "    ViaRoute {{ path: {:?}, owner: {owner}, methods: &{:?}, via: {v:?} }},",
                    r.path, r.methods
                )?;
            }
            Some(other) => {
                return Err(format!(
                    "routes.toml {}: via {other:?} (relative file under src/, on a non-catch_all owner = \"rust\" route)",
                    r.path
                )
                .into())
            }
        }
    }
    if catch_alls > 1 {
        return Err("routes.toml: more than one catch_all route".into());
    }
    out.push_str("];\n");
    elsewhere.push_str("];\n");
    out.push_str(&elsewhere);
    let dest = PathBuf::from(std::env::var("OUT_DIR")?).join("routes_gen.rs");
    std::fs::write(dest, out)?;
    Ok(())
}
