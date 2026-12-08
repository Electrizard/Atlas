use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::provider::{
    AiProvider, ChatMessage, ChatReply, FunctionDefinition, ProviderCapabilities, ToolDefinition,
};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
struct ApiChatResponse {
    message: ChatReply,
}

pub struct OllamaProvider {
    model: String,
    context_tokens: u32,
}

impl OllamaProvider {
    pub fn new(model: String, context_tokens: u32) -> Result<Self, String> {
        if model.is_empty()
            || model.len() > 120
            || !model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".:_/-".contains(c))
        {
            return Err("Invalid local Ollama model name.".into());
        }
        if !(2048..=16384).contains(&context_tokens) {
            return Err("Invalid Atlas context budget.".into());
        }
        Ok(Self {
            model,
            context_tokens,
        })
    }

    pub fn models(&self) -> Result<Vec<String>, String> {
        let value = self.request("GET", "/api/tags", None, &AtomicBool::new(false))?;
        Ok(value
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|model| {
                model
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .take(100)
            .collect())
    }

    fn model_capabilities(&self) -> Result<ProviderCapabilities, String> {
        let response = self.request(
            "POST",
            "/api/show",
            Some(json!({"model":self.model})),
            &AtomicBool::new(false),
        )?;
        Ok(parse_capabilities(&response))
    }
}

impl AiProvider for OllamaProvider {
    fn capabilities(&self) -> Result<ProviderCapabilities, String> {
        self.model_capabilities()
    }

    fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        cancelled: &AtomicBool,
    ) -> Result<ChatReply, String> {
        let body = json!({
            "model": self.model,
            "messages": messages,
            "tools": tools,
            "stream": false,
            "options": { "num_ctx": self.context_tokens, "num_predict": 700, "temperature": 0.2 }
        });
        let response = self.request("POST", "/api/chat", Some(body), cancelled)?;
        serde_json::from_value::<ApiChatResponse>(response)
            .map(|reply| reply.message)
            .map_err(|_| {
                "Ollama returned an unsupported response. Check the local Ollama version and model."
                    .into()
            })
    }
}

impl OllamaProvider {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        cancelled: &AtomicBool,
    ) -> Result<Value, String> {
        let address = ("127.0.0.1", 11434)
            .to_socket_addrs()
            .map_err(|_| "Could not resolve local Ollama.".to_string())?
            .next()
            .ok_or_else(|| "Local Ollama is unavailable.".to_string())?;
        if !address.ip().is_loopback() {
            return Err("Ollama must use a loopback connection.".into());
        }
        let mut stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
                "Ollama is not responding at 127.0.0.1:11434. Start Ollama and try again."
                    .to_string()
            })?;
        stream
            .set_read_timeout(Some(Duration::from_millis(750)))
            .ok();
        stream.set_write_timeout(Some(Duration::from_secs(3))).ok();
        let body_text = body.map(|value| value.to_string()).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:11434\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body_text.len(),
            body_text
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|_| "Could not send a request to local Ollama.".to_string())?;
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 16 * 1024];
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err("Assistant request cancelled.".into());
            }
            if Instant::now() >= deadline {
                return Err("Ollama did not respond within Atlas's 120-second limit.".into());
            }
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if bytes.len() + read > MAX_RESPONSE_BYTES {
                        return Err("Ollama response exceeded Atlas's 2 MiB safety limit.".into());
                    }
                    bytes.extend_from_slice(&chunk[..read]);
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => return Err("The local Ollama connection ended unexpectedly.".into()),
            }
        }
        let split = bytes
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or_else(|| "Ollama returned an invalid HTTP response.".to_string())?;
        let headers = String::from_utf8_lossy(&bytes[..split]);
        let status = headers.lines().next().unwrap_or_default();
        if !status.contains(" 200 ") {
            return Err(if status.contains(" 404 ") {
                format!(
                    "Ollama does not have model '{}'. Install it in Ollama, then retry.",
                    self.model
                )
            } else {
                "Ollama returned an error. Check that the local service is ready.".into()
            });
        }
        let payload = &bytes[split + 4..];
        let decoded;
        let payload = if headers.lines().any(|line| {
            line.to_ascii_lowercase().starts_with("transfer-encoding:")
                && line.to_ascii_lowercase().contains("chunked")
        }) {
            decoded = decode_chunked(payload)?;
            decoded.as_slice()
        } else {
            payload
        };
        serde_json::from_slice(payload)
            .map_err(|_| "Ollama returned invalid JSON. Check the local Ollama version.".into())
    }
}

fn decode_chunked(mut bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    loop {
        let end = bytes
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| "Ollama returned malformed chunked data.".to_string())?;
        let size_text = std::str::from_utf8(&bytes[..end])
            .map_err(|_| "Ollama returned malformed chunked data.".to_string())?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or_default(), 16)
            .map_err(|_| "Ollama returned malformed chunked data.".to_string())?;
        bytes = &bytes[end + 2..];
        if size == 0 {
            break;
        }
        if output.len().saturating_add(size) > MAX_RESPONSE_BYTES || bytes.len() < size + 2 {
            return Err("Ollama response exceeded Atlas's safety limit or was truncated.".into());
        }
        output.extend_from_slice(&bytes[..size]);
        bytes = &bytes[size + 2..];
    }
    Ok(output)
}

fn parse_capabilities(response: &Value) -> ProviderCapabilities {
    let advertised = response
        .get("capabilities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    ProviderCapabilities {
        tool_calls: advertised.contains(&"tools"),
        structured_output: false,
        streaming: false,
    }
}

pub fn definition(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> ToolDefinition {
    ToolDefinition {
        kind: "function",
        function: FunctionDefinition {
            name,
            description,
            parameters: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_definition_is_function_typed_and_closed() {
        let tool = definition(
            "search_index",
            "Search indexed metadata",
            json!({"query":{"type":"string"}}),
            &["query"],
        );
        assert_eq!(tool.kind, "function");
        assert_eq!(tool.function.parameters["additionalProperties"], false);
    }

    #[test]
    fn chunked_responses_are_decoded_with_size_limits() {
        assert_eq!(decode_chunked(b"4\r\ntest\r\n0\r\n\r\n").unwrap(), b"test");
        assert!(decode_chunked(b"z\r\n").is_err());
    }

    #[test]
    fn model_capability_probe_fails_closed_when_tools_are_not_advertised() {
        assert!(parse_capabilities(&json!({"capabilities":["completion","tools"]})).tool_calls);
        assert!(!parse_capabilities(&json!({"capabilities":["completion"]})).tool_calls);
        assert!(!parse_capabilities(&json!({})).tool_calls);
    }
}
