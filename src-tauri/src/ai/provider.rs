use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub function: FunctionDefinition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub function: FunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: &str) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: None,
        }
    }
    pub fn user(content: &str) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: None,
        }
    }
    pub fn assistant(content: &str) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
            tool_calls: None,
            tool_name: None,
        }
    }
    pub fn tool(name: &str, content: Value) -> Self {
        Self {
            role: "tool".into(),
            content: serde_json::to_string(&content).unwrap_or_else(|_| "{}".into()),
            tool_calls: None,
            tool_name: Some(name.into()),
        }
    }

    pub fn assistant_tool_calls(calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".into(),
            content: String::new(),
            tool_calls: Some(calls),
            tool_name: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ChatReply {
    pub content: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub tool_calls: bool,
    pub structured_output: bool,
    pub streaming: bool,
}

impl ChatReply {
    pub fn as_message(&self) -> ChatMessage {
        ChatMessage {
            role: "assistant".into(),
            content: self.content.clone().unwrap_or_default(),
            tool_calls: Some(self.tool_calls.clone()),
            tool_name: None,
        }
    }
}

pub trait AiProvider: Send + Sync {
    fn capabilities(&self) -> Result<ProviderCapabilities, String>;
    fn chat(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        cancelled: &AtomicBool,
    ) -> Result<ChatReply, String>;
}
