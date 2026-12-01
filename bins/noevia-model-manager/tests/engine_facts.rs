//! The engine machine's facts on `GET /api/v1/host` (the automatic memory budget's inputs):
//! additive on the host answer, and the Docker reads behind `engine_mem_limit_gb` and
//! `other_services_gb`. Fail before: the module and the fields do not exist.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use noevia_model_manager::engine_facts::{EngineFacts, GpuFact};
use noevia_model_manager::host::HostHistory;
use serde_json::json;

fn point(history: &mut HostHistory, ts: f64) {
    history
        .sample(
            Ok("cpu 1 1 1 1"),
            Ok("MemTotal: 64458856 kB\nMemAvailable: 46137344 kB\n"),
            ts,
        )
        .unwrap();
}

#[test]
fn the_host_answer_is_unchanged_until_facts_are_published_and_additive_after() {
    let mut history = HostHistory::default();
    point(&mut history, 1.0);
    let before = serde_json::to_value(history.response()).unwrap();
    assert_eq!(
        before.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["current", "history"]
    );
    history.set_engine(EngineFacts {
        gpus: Some(vec![GpuFact {
            id: "card0".into(),
            pci: Some("0000:04:00.0".into()),
            vram_total_mib: 16303,
            source: "env",
        }]),
        engine_mem_limit_gb: Some(40.0),
        other_services_gb: Some(10.5),
    });
    let after = serde_json::to_value(history.response()).unwrap();
    // Every old field is as it was.
    assert_eq!(after["current"], before["current"]);
    assert_eq!(after["history"], before["history"]);
    assert_eq!(after["gpus"][0]["vram_total_mib"], json!(16303));
    assert_eq!(after["engine_mem_limit_gb"], json!(40.0));
    assert_eq!(after["other_services_gb"], json!(10.5));
    // Facts with nothing known add nothing.
    history.set_engine(EngineFacts::default());
    assert_eq!(serde_json::to_value(history.response()).unwrap(), before);
}

#[cfg(feature = "native-backends")]
mod docker {
    use super::*;
    use noevia_model_manager::backend_stats::{DockerApi, Raw};
    use noevia_model_manager::engine_facts::docker_facts;
    use noevia_model_manager::Job;
    use std::collections::HashMap;

    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    /// A Docker that answers fixed paths and records what it was asked (reads only).
    struct Fake {
        answers: HashMap<String, serde_json::Value>,
        asked: std::sync::Mutex<Vec<String>>,
    }
    impl DockerApi for Fake {
        fn get<'a>(&'a self, path: &'a str) -> Job<'a, Raw> {
            Box::pin(async move {
                self.asked.lock().unwrap().push(path.to_owned());
                Ok(match self.answers.get(path) {
                    Some(v) => Raw {
                        status: 200,
                        reason: "OK".into(),
                        body: serde_json::to_vec(v).unwrap(),
                    },
                    None => Raw {
                        status: 404,
                        reason: "Not Found".into(),
                        body: Vec::new(),
                    },
                })
            })
        }
    }

    fn id(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    fn stats(anon_gib: f64) -> serde_json::Value {
        json!({"memory_stats": {"usage": (anon_gib + 1.0) * GIB, "limit": 61.0 * GIB,
            "stats": {"anon": anon_gib * GIB, "inactive_file": GIB}}})
    }

    fn machine() -> Fake {
        let mut answers = HashMap::new();
        answers.insert(
            "/containers/json?all=true&limit=1025&size=false".to_owned(),
            json!([
                {"Id": id(1), "Names": ["/noevia-inference-llama-1"], "State": "running"},
                {"Id": id(2), "Names": ["/noevia-inference-kev-1"], "State": "running"},
                {"Id": id(3), "Names": ["/noevia-inference-laya-1"], "State": "running"},
                {"Id": id(4), "Names": ["/noevia-inference-old-1"], "State": "exited"},
                {"Id": id(5), "Names": ["/model-loader"], "State": "running"},
                {"Id": id(6), "Names": ["/noevia-inference-broken-1"], "State": "running"}
            ]),
        );
        answers.insert(
            format!("/containers/{}/json", id(1)),
            json!({"HostConfig": {"Memory": 40.0 * GIB}}),
        );
        answers.insert(
            format!("/containers/{}/stats?stream=false", id(2)),
            stats(4.7),
        );
        answers.insert(
            format!("/containers/{}/stats?stream=false", id(3)),
            stats(2.0),
        );
        answers.insert(
            format!("/containers/{}/stats?stream=false", id(4)),
            stats(9.0),
        );
        answers.insert(
            format!("/containers/{}/stats?stream=false", id(5)),
            stats(0.2),
        );
        // id(6): its stats read fails (404): skipped, not zero-filled into an error.
        Fake {
            answers,
            asked: std::sync::Mutex::new(Vec::new()),
        }
    }

    #[tokio::test]
    async fn the_engine_limit_and_the_other_running_services_are_read() {
        let docker = machine();
        let engines = vec!["noevia-inference-llama-1".to_owned()];
        let (limit, others) = docker_facts(&docker, &engines).await.unwrap();
        assert_eq!(limit, Some(40.0));
        // 4.7 + 2.0 + 0.2: the stopped container and the engine are not counted.
        assert_eq!(others, Some(6.9));
        // Reads only, and never the engine's own stats.
        let asked = docker.asked.lock().unwrap().clone();
        assert!(asked
            .iter()
            .all(|p| !p.contains("exec") && !p.contains("restart")));
        assert!(!asked.contains(&format!("/containers/{}/stats?stream=false", id(1))));
    }

    #[tokio::test]
    async fn an_engine_without_a_limit_and_an_unreadable_list_are_unknown_not_zero() {
        let mut docker = machine();
        docker.answers.insert(
            format!("/containers/{}/json", id(1)),
            json!({"HostConfig": {"Memory": 0}}),
        );
        let engines = vec!["noevia-inference-llama-1".to_owned()];
        let (limit, others) = docker_facts(&docker, &engines).await.unwrap();
        assert_eq!((limit, others), (None, Some(6.9)));
        // No engine configured: nothing is excluded and no limit is reported.
        let (limit, _) = docker_facts(&docker, &[]).await.unwrap();
        assert_eq!(limit, None);
        // The container list cannot be read: no figures at all.
        docker.answers.clear();
        assert!(docker_facts(&docker, &engines).await.is_none());
    }
}
