//! An in-process mock engine: speed is a function of the knobs, quality and recall can break
//! with the KV type, and a client-SDK shim can strip request keys before the "engine" parses the
//! body (it then runs with its defaults, as the real one does).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use crate::*;
use serde_json::Value;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

pub struct MockClock(pub Rc<Cell<u64>>);

impl Clock for MockClock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}

#[derive(Clone, Debug)]
pub struct MockCfg {
    /// `-ngl` above this does not fit: the launch fails with out of memory.
    pub fit_layers: u32,
    /// Top-level body keys a client SDK in front of the engine drops.
    pub strip_keys: Vec<&'static str>,
    /// The engine keeps no request log.
    pub no_log: bool,
    /// With q8_0 KV the arithmetic answers go wrong.
    pub q8_breaks_quality: bool,
    /// With q8_0 KV three needles are missed.
    pub q8_misses_needles: bool,
    /// The model answers a tool request with a tool call.
    pub tool_calls: bool,
    /// Tokens of thinking before the answer when thinking is on.
    pub think_tokens: u64,
    /// The first requests that time out (after a second each).
    pub timeouts: u32,
    pub load_ms: u64,
}

impl Default for MockCfg {
    fn default() -> MockCfg {
        MockCfg {
            fit_layers: 24,
            strip_keys: Vec::new(),
            no_log: false,
            q8_breaks_quality: true,
            q8_misses_needles: false,
            tool_calls: true,
            think_tokens: 600,
            timeouts: 0,
            load_ms: 5000,
        }
    }
}

/// One request as the engine ran it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub step: StepKind,
    pub knobs: Knobs,
    pub applied: BTreeMap<String, f64>,
    pub thinking: Option<bool>,
    pub keys: Vec<String>,
}

pub struct MockEngine {
    pub clock: Rc<Cell<u64>>,
    pub cfg: MockCfg,
    pub running: Option<LaunchConfig>,
    log: Vec<LogEntry>,
    pub launches: Vec<LaunchConfig>,
    pub seen: Vec<Seen>,
    pub stops: u32,
    timeouts_left: u32,
}

pub fn prefill_tps(k: &Knobs) -> f64 {
    let ub = match k.ubatch {
        256 => 0.7,
        512 => 0.9,
        1024 => 1.0,
        2048 => 0.93,
        4096 => 0.8,
        _ => 0.5,
    };
    let b = match k.batch {
        512 => 0.85,
        1024 => 0.95,
        2048 => 1.0,
        4096 => 0.97,
        8192 => 0.9,
        _ => 0.7,
    };
    1000.0 * ub * b
}

pub fn decode_tps(k: &Knobs, fit_layers: u32) -> f64 {
    let on_gpu = f64::from(k.n_gpu_layers.min(fit_layers)) / f64::from(fit_layers);
    let mtp = match k.mtp_draft {
        0 => 1.0,
        1 => 1.2,
        2 => 1.4,
        3 => 1.5,
        4 => 1.6,
        6 => 1.45,
        _ => 1.2,
    };
    let kv = if k.kv_type == Kv::Q8_0 { 1.15 } else { 1.0 };
    40.0 * (0.5 + 0.5 * on_gpu) * mtp * kv
}

impl MockEngine {
    pub fn new(clock: Rc<Cell<u64>>, cfg: MockCfg) -> MockEngine {
        MockEngine {
            timeouts_left: cfg.timeouts,
            clock,
            cfg,
            running: None,
            log: Vec::new(),
            launches: Vec::new(),
            seen: Vec::new(),
            stops: 0,
        }
    }

    fn tick(&self, ms: u64) {
        self.clock.set(self.clock.get() + ms);
    }

    pub fn count(&self, step: StepKind) -> usize {
        self.seen.iter().filter(|s| s.step == step).count()
    }

    /// (answer, tool calls) for a prompt.
    fn answer(&self, prompt: &str, tools: bool, knobs: &Knobs) -> (String, Vec<ToolCall>) {
        let q8 = knobs.kv_type == Kv::Q8_0;
        if tools {
            if !self.cfg.tool_calls {
                return ("I have no tools.".into(), Vec::new());
            }
            let id = prompt
                .split_whitespace()
                .find(|w| w.starts_with("QA-"))
                .unwrap()
                .trim_end_matches('.');
            let call = ToolCall {
                name: TOOL_NAME.into(),
                arguments: format!("{{\"order_id\":\"{id}\"}}"),
            };
            return (String::new(), vec![call]);
        }
        if prompt.contains("give the access code for each") {
            let skip = if q8 && self.cfg.q8_misses_needles {
                3
            } else {
                0
            };
            let found: Vec<String> = prompt
                .lines()
                .filter_map(|l| l.strip_prefix("The access code for "))
                .map(|l| l.trim_end_matches('.').replace(" is ", ": "))
                .skip(skip)
                .collect();
            return (found.join("\n"), Vec::new());
        }
        if let Some(task) = quality_tasks().iter().find(|t| t.prompt == prompt) {
            let wrong = q8 && self.cfg.q8_breaks_quality;
            let a = match task.id {
                "multiply" if wrong => "390",
                "multiply" => "391",
                "marbles" if wrong => "8",
                "marbles" => "7",
                "echo" => "QA-7341-ZETA",
                "json" => "{\"a\": 1, \"b\": 2}",
                "sort" => "apple, mango, pear",
                "compare" => "0.8",
                other => panic!("no mock answer for task {other}"),
            };
            return (a.into(), Vec::new());
        }
        if prompt.ends_with("one number per line.") {
            let n: Vec<String> = (1..=60).map(|i| i.to_string()).collect();
            return (n.join("\n"), Vec::new());
        }
        ("ready".into(), Vec::new())
    }
}

impl Engine for MockEngine {
    fn launch(&mut self, config: &LaunchConfig) -> Result<(), EngineError> {
        assert!(
            self.running.is_none(),
            "launch while an instance is running"
        );
        self.launches.push(config.clone());
        if config.knobs.n_gpu_layers > self.cfg.fit_layers {
            self.tick(1000);
            return Err(EngineError::OutOfMemory);
        }
        if self.cfg.load_ms > config.timeout_ms {
            self.tick(config.timeout_ms);
            return Err(EngineError::Timeout);
        }
        self.tick(self.cfg.load_ms);
        self.log.clear();
        self.running = Some(config.clone());
        Ok(())
    }

    fn request(&mut self, request: &Request) -> Result<Reply, EngineError> {
        let Some(run) = self.running.clone() else {
            return Err(EngineError::Transport);
        };
        if self.timeouts_left > 0 {
            self.timeouts_left -= 1;
            self.tick(request.timeout_ms.min(1000));
            return Err(EngineError::Timeout);
        }
        // the client SDK in front of the engine drops what it does not know
        let mut body = request.body.as_object().unwrap().clone();
        for k in &self.cfg.strip_keys {
            body.remove(*k);
        }
        // the engine: its defaults, then the top-level keys it reads itself
        let mut applied: BTreeMap<String, f64> = [
            ("temperature", 0.8),
            ("top_p", 0.95),
            ("top_k", 40.0),
            ("min_p", 0.05),
            ("presence_penalty", 0.0),
            ("repeat_penalty", 1.0),
            ("n_predict", -1.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        for (k, v) in applied.iter_mut() {
            if let Some(got) = body.get(k).and_then(Value::as_f64) {
                *v = got;
            }
        }
        let thinking = body
            .get("chat_template_kwargs")
            .and_then(|k| k.get("enable_thinking"))
            .and_then(Value::as_bool);
        let prompt = body["messages"][0]["content"].as_str().unwrap();
        let prompt_tokens = prompt.split_whitespace().count() as u64 * 2;
        if prompt_tokens > run.ctx {
            return Err(EngineError::ContextOverflow);
        }
        let (answer, tool_calls) = self.answer(prompt, body.contains_key("tools"), &run.knobs);
        let think = if thinking == Some(true) {
            self.cfg.think_tokens
        } else {
            0
        };
        let natural = think + (answer.split_whitespace().count() as u64).max(1);
        let n_predict = applied["n_predict"];
        let cap = if n_predict < 0.0 {
            run.ctx - prompt_tokens
        } else {
            n_predict as u64
        };
        // an answer cut off inside the thinking block (or mid-answer) has no usable content
        let (content, tool_calls, predicted, hit) = if natural > cap {
            (String::new(), Vec::new(), cap, true)
        } else {
            (answer, tool_calls, natural, false)
        };
        let prefill = prefill_tps(&run.knobs);
        let decode = decode_tps(&run.knobs, self.cfg.fit_layers);
        let prompt_ms = prompt_tokens as f64 / prefill * 1000.0;
        let predicted_ms = predicted as f64 / decode * 1000.0;
        let took = (prompt_ms + predicted_ms).ceil() as u64;
        if took > request.timeout_ms {
            self.tick(request.timeout_ms);
            return Err(EngineError::Timeout);
        }
        self.tick(took);
        self.log.push(LogEntry {
            applied: applied.clone(),
        });
        self.seen.push(Seen {
            step: request.step,
            knobs: run.knobs,
            applied,
            thinking,
            keys: body.keys().cloned().collect(),
        });
        Ok(Reply {
            content,
            tool_calls,
            timings: Timings {
                prompt_tokens,
                prompt_ms,
                predicted_tokens: predicted,
                predicted_ms,
            },
            first_answer_ms: prompt_ms + think.min(predicted) as f64 / decode * 1000.0,
            hit_output_cap: hit,
        })
    }

    fn request_log(&mut self) -> Result<Vec<LogEntry>, EngineError> {
        if self.cfg.no_log {
            return Ok(Vec::new());
        }
        Ok(self.log.clone())
    }

    fn stop(&mut self) {
        self.stops += 1;
        self.running = None;
    }
}
