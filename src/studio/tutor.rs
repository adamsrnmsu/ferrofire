//! The optional AI tutor: the learner's own API key, kept in memory, sent only to the provider host. The module asks the
//! provider (Anthropic Messages API, non-streaming, tool use) and answers tool calls with the studio actions. It
//! never sees a lesson's reference solution: the prompt is built from the learner-facing lesson view only.
//! Every error leaves through `scrub`, which removes the key and any `x-api-key` header text.
//! ponytail: no streaming and no second provider; add one behind `Provider` when asked.

use super::actions::{self, SimRequest};
use super::http::AppState;
use super::workspace::Op;
use crate::elastic::http::Http;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Mutex;

const SYSTEM: &str = include_str!("../../docs/lessons/tutor-prompt.md");
pub const MAX_ROUNDS: usize = 8;
const MAX_TOKENS: u32 = 2048;
const MAX_QUESTION: usize = 4000;
const MAX_TOOL_TEXT: usize = 20_000;
pub const HAIKU: &str = "claude-haiku-5-5";
pub const SONNET: &str = "claude-sonnet-5-5";
const HOST: &str = "https://api.anthropic.com";

pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Value>,
    pub tools: Vec<Value>,
    pub max_tokens: u32,
}

impl ChatRequest {
    pub fn body(&self) -> Value {
        let mut b = json!({"model": self.model, "max_tokens": self.max_tokens, "system": self.system, "messages": self.messages});
        if !self.tools.is_empty() {
            b["tools"] = json!(self.tools);
        }
        b
    }
}

pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

pub struct ChatReply {
    /// The assistant's content blocks as received, sent back unchanged with the tool results.
    pub content: Value,
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

/// One chat turn with a model provider. `key` is the learner's API key: the provider sends it nowhere else.
pub trait Provider: Send + Sync {
    fn chat(&self, key: &str, req: &ChatRequest) -> Result<ChatReply, String>;
}

pub struct Anthropic {
    url: String,
}

impl Anthropic {
    pub fn new() -> Anthropic {
        Anthropic::at(HOST)
    }
    pub fn at(url: &str) -> Anthropic {
        Anthropic { url: url.into() }
    }
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Default for Anthropic {
    fn default() -> Anthropic {
        Anthropic::new()
    }
}

impl Provider for Anthropic {
    fn chat(&self, key: &str, req: &ChatRequest) -> Result<ChatReply, String> {
        let h = vec![
            ("x-api-key".to_string(), key.to_string()),
            ("anthropic-version".to_string(), "2023-06-01".to_string()),
        ];
        let http = Http::with_headers(&self.url, h)?;
        let (code, body) = http.request(
            "POST",
            "/v1/messages",
            "application/json",
            req.body().to_string().as_bytes(),
        )?;
        parse_reply(code, &body)
    }
}

/// The reply of a Messages API call: its text, its tool calls, or one error line.
pub fn parse_reply(code: u16, body: &[u8]) -> Result<ChatReply, String> {
    let v: Value = serde_json::from_slice(body).map_err(|_| {
        format!("the provider answered {code} with a reply that is not complete JSON")
    })?;
    if code == 401 {
        return Err("the provider answered 401: the API key was rejected".into());
    }
    if code != 200 {
        let m = v["error"]["message"].as_str().unwrap_or("no message");
        return Err(format!("the provider answered {code}: {m}"));
    }
    if v["stop_reason"] == "refusal" {
        return Err("the provider declined to answer".into());
    }
    let content = v["content"].clone();
    let blocks = content
        .as_array()
        .ok_or("the provider reply has no content")?;
    fn text(b: &Value) -> Option<&str> {
        (b["type"] == "text").then(|| b["text"].as_str().unwrap_or(""))
    }
    let calls = blocks.iter().filter(|b| b["type"] == "tool_use");
    let cut = v["stop_reason"] == "max_tokens";
    if cut && calls.clone().next().is_some() {
        return Err("the provider reply was cut off in the middle of a tool call".into());
    }
    let mut text = blocks
        .iter()
        .filter_map(text)
        .collect::<Vec<_>>()
        .join("\n");
    if cut {
        text.push_str(" [answer was cut off]");
    }
    Ok(ChatReply {
        text,
        tool_calls: calls
            .map(|b| ToolCall {
                id: b["id"].as_str().unwrap_or("").into(),
                name: b["name"].as_str().unwrap_or("").into(),
                input: b["input"].clone(),
            })
            .collect(),
        content,
    })
}

/// The key, in memory only. Not `Debug` and not `Serialize`: nothing can print it by accident.
pub struct KeyStore(Mutex<Option<String>>);

impl KeyStore {
    pub fn new(seed: Option<String>) -> KeyStore {
        KeyStore(Mutex::new(seed.filter(|k| key_ok(k))))
    }
    pub fn set(&self, key: &str) -> Result<(), String> {
        if !key_ok(key) {
            return Err("that is not an API key: it must be printable text with no spaces".into());
        }
        *self.0.lock().unwrap() = Some(key.into());
        Ok(())
    }
    pub fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    pub fn configured(&self) -> bool {
        self.get().is_some()
    }
}

/// A header value must not carry a line break: printable ASCII only.
fn key_ok(k: &str) -> bool {
    !k.is_empty() && k.len() <= 512 && k.bytes().all(|b| b.is_ascii_graphic())
}

pub struct Tutor {
    pub keys: KeyStore,
    pub provider: Box<dyn Provider>,
    /// The `--listen` address is loopback: only then is a key accepted.
    pub listen_loopback: bool,
    /// Setting `tutor.model`: used for every call when set.
    pub model: Option<String>,
}

impl Tutor {
    pub fn new(listen_loopback: bool, key: Option<String>, model: Option<String>) -> Tutor {
        Tutor::with(Box::new(Anthropic::new()), listen_loopback, key, model)
    }
    pub fn with(
        provider: Box<dyn Provider>,
        listen_loopback: bool,
        key: Option<String>,
        model: Option<String>,
    ) -> Tutor {
        Tutor {
            keys: KeyStore::new(key),
            provider,
            listen_loopback,
            model: model.filter(|m| !m.is_empty()),
        }
    }
    /// The cheap model for hints; the stronger one when the tutor edits.
    pub fn model_for(&self, build_for_me: bool) -> String {
        match (&self.model, build_for_me) {
            (Some(m), _) => m.clone(),
            (None, true) => SONNET.into(),
            (None, false) => HAIKU.into(),
        }
    }
    /// A key is accepted only when both the listen address and the peer socket are loopback (not the Host header).
    pub fn key_allowed(&self, peer: Option<SocketAddr>) -> bool {
        self.listen_loopback && peer.is_some_and(|p| p.ip().to_canonical().is_loopback())
    }
}

/// `msg` on one line, without the key or any `x-api-key` header text.
pub fn scrub(msg: &str, key: &str) -> String {
    let mut s = msg.to_string();
    if !key.is_empty() {
        s = s.replace(key, "[key]");
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(i) = rest.to_ascii_lowercase().find("x-api-key") {
        out.push_str(&rest[..i]);
        out.push_str("[header]");
        let after = rest[i + 9..].trim_start_matches([':', '=', ' ', '"', '\'', '\t']);
        let value = after.find(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        rest = after[value.unwrap_or(after.len())..].trim_start_matches(['"', '\'']);
    }
    out.push_str(rest);
    let line = out.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(400).collect()
}

#[derive(Debug, Deserialize)]
pub struct AskRequest {
    /// The learner's diagram.
    pub diagram: String,
    pub lesson: Option<String>,
    #[serde(default)]
    pub step: usize,
    pub question: String,
    #[serde(default)]
    pub build_for_me: bool,
}

/// The lesson text the tutor may see: the title, goal and each step up to `step`; a step's `learn` only once passed.
/// Hints and `show` ops are not in the learner view, so they cannot leak.
fn lesson_text(name: &str, step: usize) -> Result<String, String> {
    let l = actions::lesson_get(name).map_err(|e| e.to_string())?;
    let mut t = format!(
        "Lesson: {}\nGoal: {}\nThe learner is on step {}.\n",
        l.title, l.goal, step
    );
    for (i, s) in l.steps.iter().enumerate().take(step + 1) {
        t += &format!("\nStep {i}: {}\n{}\n", s.title, s.say);
        for c in &s.checks {
            t += &format!("Check: {}\n", c.text);
        }
        if i < step {
            t += &format!("What it taught: {}\n", s.learn);
        }
    }
    Ok(t)
}

fn tool(name: &str, doc: &str, props: Value, required: &[&str]) -> Value {
    json!({"name": name, "description": doc, "input_schema": {"type": "object", "properties": props, "required": required}})
}

fn tool_defs(build: bool) -> Vec<Value> {
    let mut t = vec![
        tool("get_diagram", "The learner's diagram and its revision number.", json!({}), &[]),
        tool("validate", "Issues that stop the diagram from loading (empty: valid).", json!({}), &[]),
        tool("tags", "The tags the diagram publishes, with kind and limits.", json!({}), &[]),
        tool(
            "explain",
            "How one published tag is computed.",
            json!({"tag": {"type": "string"}}),
            &["tag"],
        ),
        tool(
            "simulate",
            "Run the diagram for `seconds`; returns a summary of each series. `writes` set input tags at times: {t, tag, value}, where value is a number, a bool or, for a tag with modes, a mode name.",
            json!({"seconds": {"type": "number"}, "tags": {"type": "array", "items": {"type": "string"}},
                "writes": {"type": "array", "items": {"type": "object"}}}),
            &["seconds"],
        ),
    ];
    if build {
        t.push(tool(
            "edit",
            "Apply studio ops to the learner's diagram. `base_rev` is the revision from get_diagram; a stale one is refused.",
            json!({"ops": {"type": "array", "items": {"type": "object"}}, "base_rev": {"type": "integer"}}),
            &["ops", "base_rev"],
        ));
    }
    t
}

/// At most 12 evenly spaced samples of each series, with its final, minimum and maximum.
fn summarize(t: &actions::Trace) -> Value {
    let stride = (t.t.len() / 12).max(1);
    let series = t.series.iter().map(|(k, v)| {
        let fold = |f: fn(f64, f64) -> f64| v.iter().copied().reduce(f);
        let pts: Vec<_> = (0..v.len()).step_by(stride).map(|i| json!([t.t[i], v[i]])).collect();
        (k.clone(), json!({"final": v.last(), "min": fold(f64::min), "max": fold(f64::max), "samples": pts}))
    });
    json!({"t_end": t.t.last(), "refused": t.refused, "series": series.collect::<serde_json::Map<_, _>>()})
}

struct Ctx<'a> {
    st: &'a AppState,
    diagram: &'a str,
}

fn run_tool(c: &Ctx, name: &str, input: &Value) -> Result<Value, String> {
    match name {
        "get_diagram" => c.get().map(|(d, rev)| json!({"diagram": d, "rev": rev})),
        "validate" => Ok(json!({"issues": actions::validate(&c.get()?.0, c.dir())})),
        "tags" => c.source().and_then(|s| {
            actions::tags(s, c.dir())
                .map(|t| json!({"tags": t}))
                .map_err(|i| i.message)
        }),
        "explain" => explain(c, input),
        "simulate" => simulate(c, input),
        "edit" => edit(c, input),
        _ => Err(format!("no tool `{name}`")),
    }
}

impl Ctx<'_> {
    fn dir(&self) -> &std::path::Path {
        self.st.cfg.dir.as_path()
    }
    fn get(&self) -> Result<(crate::model::diagram::Diagram, u64), String> {
        self.st
            .ws
            .lock()
            .unwrap()
            .get(self.diagram)
            .map_err(|e| e.to_string())
    }
    fn source(&self) -> Result<actions::Source, String> {
        let s = self.st.ws.lock().unwrap().source(self.diagram);
        s.map(|s| s.0).map_err(|e| e.to_string())
    }
}

fn explain(c: &Ctx, input: &Value) -> Result<Value, String> {
    let tag = input["tag"].as_str().ok_or("explain needs a `tag`")?;
    actions::explain(&c.get()?.0, c.dir(), tag).map(Value::from)
}

fn simulate(c: &Ctx, input: &Value) -> Result<Value, String> {
    let r: SimRequest = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    match actions::simulate(c.source()?, c.dir(), &r) {
        Ok(t) => Ok(summarize(&t)),
        Err(actions::SimError::Load(i)) => Ok(json!({"issues": i})),
        Err(actions::SimError::Bad(m)) => Err(m),
    }
}

/// Edits go through `Workspace::edit` with the `base_rev` the model read, so a stale one is refused and the learner's Undo works.
fn edit(c: &Ctx, input: &Value) -> Result<Value, String> {
    let ops: Vec<Op> = serde_json::from_value(input["ops"].clone()).map_err(|e| e.to_string())?;
    let rev = input["base_rev"]
        .as_u64()
        .ok_or("edit needs `base_rev` from get_diagram")?;
    let e =
        c.st.ws
            .lock()
            .unwrap()
            .edit(c.diagram, Some(rev), &ops)
            .map_err(|e| e.to_string())?;
    Ok(json!({"rev": e.rev}))
}

fn tool_result(c: &Ctx, call: &ToolCall, build: bool) -> Value {
    let r = match call.name.as_str() {
        "edit" if !build => Err("editing is off".to_string()),
        n => run_tool(c, n, &call.input),
    };
    let (text, err) = match r {
        Ok(v) => (v.to_string(), false),
        Err(m) => (m, true),
    };
    let text: String = text.chars().take(MAX_TOOL_TEXT).collect();
    json!({"type": "tool_result", "tool_use_id": call.id, "content": text, "is_error": err})
}

/// Answer one question. Any failure is one scrubbed line.
pub fn ask(st: &AppState, key: &str, r: &AskRequest) -> Result<String, String> {
    let t = &st.tutor;
    drive(
        st,
        t.provider.as_ref(),
        key,
        &t.model_for(r.build_for_me),
        r,
    )
    .map_err(|e| scrub(&e, key))
}

fn drive(
    st: &AppState,
    p: &dyn Provider,
    key: &str,
    model: &str,
    r: &AskRequest,
) -> Result<String, String> {
    if r.question.trim().is_empty() || r.question.chars().count() > MAX_QUESTION {
        return Err(format!(
            "the question must be 1 to {MAX_QUESTION} characters"
        ));
    }
    st.ws
        .lock()
        .unwrap()
        .get(&r.diagram)
        .map_err(|e| e.to_string())?;
    let mut system = SYSTEM.to_string();
    if let Some(l) = &r.lesson {
        system += &format!("\n---\n{}", lesson_text(l, r.step)?);
    }
    let c = Ctx {
        st,
        diagram: &r.diagram,
    };
    let mut messages = vec![json!({"role": "user", "content": r.question})];
    for _ in 0..MAX_ROUNDS {
        let req = ChatRequest {
            model: model.into(),
            system: system.clone(),
            messages: messages.clone(),
            tools: tool_defs(r.build_for_me),
            max_tokens: MAX_TOKENS,
        };
        let reply = p.chat(key, &req)?;
        if reply.tool_calls.is_empty() {
            return Ok(reply.text).and_then(|t| {
                if t.is_empty() {
                    Err("the provider returned no answer".into())
                } else {
                    Ok(t)
                }
            });
        }
        let results: Vec<Value> = reply
            .tool_calls
            .iter()
            .map(|k| tool_result(&c, k, r.build_for_me))
            .collect();
        messages.push(json!({"role": "assistant", "content": reply.content}));
        messages.push(json!({"role": "user", "content": results}));
    }
    Err(format!(
        "the tutor stopped after {MAX_ROUNDS} rounds of tool calls"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_key_and_header_text_and_joins_lines() {
        assert_eq!(scrub("a sk-1 b sk-1", "sk-1"), "a [key] b [key]");
        assert_eq!(scrub("bad X-Api-Key: sk-x. next", ""), "bad [header] next");
        assert_eq!(
            scrub("hdr x-api-key=\"abc\" end x-api-key", ""),
            "hdr [header] end [header]"
        );
        assert_eq!(scrub("l1\r\nl2\n\n l3", "k"), "l1 l2 l3");
        assert_eq!(scrub(&"é".repeat(500), "").chars().count(), 400);
        assert_eq!(scrub("no secrets", "zz"), "no secrets");
    }

    #[test]
    fn keys_are_printable_text_only() {
        let k = KeyStore::new(Some("a b".into()));
        assert!(!k.configured());
        assert!(k.set("").is_err() && k.set("a\r\nb").is_err() && k.set("a b").is_err());
        assert!(k.set(&"k".repeat(513)).is_err() && !k.configured());
        k.set(&"k".repeat(512)).unwrap();
        assert!(k.configured());
        k.clear();
        assert!(k.get().is_none());
        assert!(KeyStore::new(Some("sk-1".into())).configured());
    }

    #[test]
    fn model_setting_overrides_and_peer_must_be_loopback() {
        let t = Tutor::new(true, None, None);
        assert_eq!(
            (t.model_for(false).as_str(), t.model_for(true).as_str()),
            (HAIKU, SONNET)
        );
        let t = Tutor::new(true, None, Some("m".into()));
        assert_eq!(
            (t.model_for(false).as_str(), t.model_for(true).as_str()),
            ("m", "m")
        );
        assert_eq!(
            Tutor::new(true, None, Some(String::new())).model_for(false),
            HAIKU
        );
        let peer = |s: &str| s.parse::<SocketAddr>().ok();
        assert!(t.key_allowed(peer("127.0.0.1:1")));
        assert!(!t.key_allowed(peer("192.168.1.1:1")) && !t.key_allowed(None));
        assert!(!Tutor::new(false, None, None).key_allowed(peer("127.0.0.1:1")));
    }

    #[test]
    fn replies_parse_into_text_and_tool_calls() {
        let b = br#"{"stop_reason":"tool_use","content":[{"type":"text","text":"a"},{"type":"thinking","thinking":""},
            {"type":"text","text":"b"},{"type":"tool_use","id":"i","name":"tags","input":{"x":1}}]}"#;
        let r = parse_reply(200, b).unwrap();
        assert_eq!(r.text, "a\nb");
        assert_eq!(
            (
                r.tool_calls.len(),
                r.tool_calls[0].name.as_str(),
                r.tool_calls[0].id.as_str()
            ),
            (1, "tags", "i")
        );
        assert_eq!(r.tool_calls[0].input["x"], 1);
        assert_eq!(r.content.as_array().unwrap().len(), 4);
        let e = |c, b: &[u8]| parse_reply(c, b).err().unwrap();
        assert!(e(429, br#"{"error":{"message":"slow"}}"#).contains("429: slow"));
        assert!(e(500, br#"{}"#).contains("500: no message"));
        assert_eq!(
            e(401, br#"{"error":{"message":"invalid x-api-key"}}"#),
            "the provider answered 401: the API key was rejected"
        );
        assert!(e(200, b"{\"con").contains("not complete JSON"));
        assert!(e(200, br#"{"stop_reason":"refusal","content":[]}"#).contains("declined"));
        assert!(e(200, br#"{"stop_reason":"end_turn"}"#).contains("no content"));
        assert!(e(
            200,
            br#"{"stop_reason":"max_tokens","content":[{"type":"tool_use","id":"i","name":"t","input":{}}]}"#
        )
        .contains("cut off"));
        let cut = parse_reply(
            200,
            br#"{"stop_reason":"max_tokens","content":[{"type":"text","text":"abc"}]}"#,
        )
        .unwrap();
        assert_eq!(cut.text, "abc [answer was cut off]");
    }

    #[test]
    fn request_body_has_tools_only_when_given() {
        let mut r = ChatRequest {
            model: "m".into(),
            system: "s".into(),
            messages: vec![],
            tools: vec![],
            max_tokens: 5,
        };
        assert!(r.body().get("tools").is_none());
        assert_eq!(
            (r.body()["max_tokens"].clone(), r.body()["system"].clone()),
            (json!(5), json!("s"))
        );
        r.tools = tool_defs(false);
        assert_eq!(r.body()["tools"].as_array().unwrap().len(), 5);
        assert_eq!(tool_defs(true).len(), 6);
    }

    #[test]
    fn trace_summary_keeps_extremes_and_a_dozen_samples() {
        let t = actions::Trace {
            t: (0..100).map(f64::from).collect(),
            series: [(
                "y".to_string(),
                (0..100).map(|i| f64::from((i * 7) % 50)).collect(),
            )]
            .into(),
            refused: vec![],
        };
        let s = summarize(&t);
        let y = &s["series"]["y"];
        assert_eq!(
            (y["min"].clone(), y["max"].clone(), y["final"].clone()),
            (json!(0.0), json!(49.0), json!(43.0))
        );
        assert_eq!(
            (y["samples"].as_array().unwrap().len(), s["t_end"].clone()),
            (13, json!(99.0))
        );
        assert_eq!(y["samples"][1], json!([8.0, 6.0]));
    }
}
