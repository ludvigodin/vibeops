use crate::model::{error, Result};
use serde_json::{json, Value};
use std::{
    io::Write,
    time::{Duration, Instant},
};

enum Phase {
    Initialize,
    NewSession,
    SetMode,
    Prompt,
}

pub struct Session {
    cwd: String,
    prompt: String,
    id: String,
    mode_config_id: Option<String>,
    phase: Phase,
    deadline: Instant,
}

pub enum Update {
    Text(String),
    Activity(&'static str),
    Complete,
}

impl Session {
    pub fn new(cwd: String, prompt: String) -> Self {
        Self {
            cwd,
            prompt,
            id: String::new(),
            mode_config_id: None,
            phase: Phase::Initialize,
            deadline: Instant::now(),
        }
    }

    pub fn start(&mut self, input: &mut impl Write) -> Result<()> {
        self.request(input, "initialize", json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name": "vibeops", "title": "VibeOps", "version": env!("CARGO_PKG_VERSION")},
        }))
    }

    pub fn pending_timeout(&self) -> bool {
        !matches!(self.phase, Phase::Prompt) && Instant::now() >= self.deadline
    }

    pub fn cancel(&self, input: &mut impl Write) {
        if matches!(self.phase, Phase::Prompt) {
            let _ = send(
                input,
                json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": self.id}}),
            );
        }
    }

    pub fn accept(&mut self, input: &mut impl Write, line: &str) -> Result<Option<Update>> {
        let message: Value =
            serde_json::from_str(line).map_err(|_| "The ACP process returned invalid JSON.")?;
        if message["jsonrpc"] != "2.0" {
            return Err("The ACP process returned an invalid JSON-RPC envelope.".into());
        }
        if let Some(method) = message["method"].as_str() {
            if let Some(id) = message.get("id") {
                let response = if method == "session/request_permission" {
                    json!({"result":{"outcome":{"outcome":"cancelled"}}})
                } else {
                    json!({"error":{"code":-32601,"message":"This client does not grant filesystem or terminal access."}})
                };
                let mut response = response;
                response["jsonrpc"] = json!("2.0");
                response["id"] = id.clone();
                send(input, response)?;
                return Ok(Some(Update::Activity(
                    "Declined an ACP client capability request.",
                )));
            }
            if method == "session/update"
                && message["params"]["sessionId"] == self.id
                && !self.id.is_empty()
            {
                let update = &message["params"]["update"];
                return match update["sessionUpdate"].as_str() {
                    Some("agent_message_chunk") if matches!(self.phase, Phase::Prompt) => {
                        Ok(update["content"]["text"]
                            .as_str()
                            .map(|text| Update::Text(text.to_owned())))
                    }
                    Some("tool_call") | Some("tool_call_update") => {
                        Ok(Some(Update::Activity("ACP tool activity")))
                    }
                    Some("plan") => Ok(Some(Update::Activity("ACP plan updated"))),
                    Some("current_mode_update") if !read_only(&update["currentModeId"]) => {
                        Err("The ACP agent switched out of an approved read-only mode.".into())
                    }
                    Some("config_option_update") if matches!(self.phase, Phase::Prompt) => {
                        if let Some(id) = &self.mode_config_id {
                            if !has_read_only_config(update, id) {
                                return Err(
                                    "The ACP agent no longer reports the approved read-only mode."
                                        .into(),
                                );
                            }
                        }
                        Ok(None)
                    }
                    _ => Ok(None),
                };
            }
            return Ok(None);
        }
        if message["id"].as_u64() != Some(self.phase.id()) {
            return Err("The ACP process returned an unexpected response ID.".into());
        }
        if message.get("error").is_some() {
            let detail = message["error"]["message"]
                .as_str()
                .unwrap_or("Unknown provider error");
            return Err(format!("ACP request failed: {detail}"));
        }
        let result = message
            .get("result")
            .ok_or("ACP response is missing its result.")?;
        match self.phase {
            Phase::Initialize => {
                if result["protocolVersion"] != 1 {
                    return Err(
                        "The installed agent does not negotiate ACP v1. Select the CLI transport."
                            .into(),
                    );
                }
                self.phase = Phase::NewSession;
                self.request(
                    input,
                    "session/new",
                    json!({"cwd": self.cwd, "mcpServers": []}),
                )?;
            }
            Phase::NewSession => {
                self.id = result["sessionId"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .ok_or("ACP session did not return a session ID.")?
                    .to_owned();
                if let Some(option) = mode_option(result) {
                    let config_id = option["id"].as_str().ok_or_else(missing_mode)?;
                    self.mode_config_id = Some(config_id.to_owned());
                    if read_only(&option["currentValue"]) {
                        self.send_prompt(input)?;
                    } else {
                        let value = read_only_option(option).ok_or_else(missing_mode)?;
                        self.phase = Phase::SetMode;
                        self.request(
                            input,
                            "session/set_config_option",
                            json!({"sessionId": self.id, "configId": config_id, "value": value}),
                        )?;
                    }
                } else if read_only(&result["modes"]["currentModeId"]) {
                    self.send_prompt(input)?;
                } else {
                    let mode = result["modes"]["availableModes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|mode| read_only(&mode["id"]))
                        .ok_or_else(missing_mode)?;
                    self.phase = Phase::SetMode;
                    self.request(
                        input,
                        "session/set_mode",
                        json!({"sessionId": self.id, "modeId": mode["id"]}),
                    )?;
                }
            }
            Phase::SetMode => {
                if self
                    .mode_config_id
                    .as_ref()
                    .is_some_and(|id| !has_read_only_config(result, id))
                {
                    return Err(missing_mode());
                }
                self.send_prompt(input)?;
            }
            Phase::Prompt => {
                return match result["stopReason"].as_str() {
                    Some("end_turn") => Ok(Some(Update::Complete)),
                    Some(reason) => Err(format!("ACP prompt stopped with reason {reason}.")),
                    None => Err("ACP prompt completed without a stop reason.".into()),
                };
            }
        }
        Ok(None)
    }

    fn send_prompt(&mut self, input: &mut impl Write) -> Result<()> {
        self.phase = Phase::Prompt;
        let prompt = std::mem::take(&mut self.prompt);
        self.request(
            input,
            "session/prompt",
            json!({"sessionId": self.id, "prompt": [{"type":"text","text":prompt}]}),
        )
    }

    fn request(&mut self, input: &mut impl Write, method: &str, params: Value) -> Result<()> {
        self.deadline = Instant::now() + Duration::from_secs(20);
        send(
            input,
            json!({"jsonrpc": "2.0", "id": self.phase.id(), "method": method, "params": params}),
        )
    }
}

impl Phase {
    fn id(&self) -> u64 {
        match self {
            Self::Initialize => 0,
            Self::NewSession => 1,
            Self::SetMode => 2,
            Self::Prompt => 3,
        }
    }
}

fn send(input: &mut impl Write, message: Value) -> Result<()> {
    serde_json::to_writer(&mut *input, &message).map_err(error)?;
    input
        .write_all(b"\n")
        .and_then(|_| input.flush())
        .map_err(error)
}

fn mode_option(result: &Value) -> Option<&Value> {
    result["configOptions"]
        .as_array()?
        .iter()
        .find(|option| option["category"] == "mode" && option["type"] == "select")
}

fn has_read_only_config(result: &Value, id: &str) -> bool {
    result["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|option| option["id"] == id && read_only(&option["currentValue"]))
}

fn read_only_option(option: &Value) -> Option<&Value> {
    let values = option["options"].as_array()?;
    values
        .iter()
        .flat_map(|value| {
            value["options"]
                .as_array()
                .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
        })
        .map(|option| &option["value"])
        .find(|value| read_only(value))
}

fn read_only(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("ask" | "read-only" | "readonly" | "read_only")
    )
}

fn missing_mode() -> String {
    "The ACP agent did not offer an Ask or read-only mode. Select the CLI transport.".into()
}
