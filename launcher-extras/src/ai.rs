//! AI launcher provider interface. Subscriptions first (AGY/Helium,
//! Codex/Astra CLIs already signed in on the VM/matcha), local model
//! optional. Interface only: shell owns consent, spawn, timeout and
//! streaming; no provider executes from the model layer, no API keys
//! in config, prompts never logged by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiProvider { Agy, Codex, Local }
impl AiProvider {
    pub fn label(self) -> &'static str { match self { Self::Agy=>"AGY (Google AI Pro)", Self::Codex=>"Codex (ChatGPT)", Self::Local=>"Local model" } }
    /// Argv template; `{prompt}` is one argv element, never shell-joined.
    pub fn argv(self, prompt: &str) -> Vec<String> {
        match self {
            Self::Agy => vec!["agy".into(), "-p".into(), prompt.into()],
            Self::Codex => vec!["codex".into(), "exec".into(), prompt.into()],
            Self::Local => vec!["ollama".into(), "run".into(), "llama3.2".into(), prompt.into()],
        }
    }
}
#[derive(Clone, Debug)]
pub struct AiRequest { pub provider: AiProvider, pub prompt: String, pub timeout_secs: u64 }
impl AiRequest {
    pub fn new(provider: AiProvider, prompt: impl Into<String>) -> Self {
        Self { provider, prompt: prompt.into(), timeout_secs: 120 }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prompt_is_single_argv() {
        let a = AiProvider::Codex.argv("hi; rm -rf /");
        assert_eq!(a.len(), 3); assert_eq!(a[2], "hi; rm -rf /");
    }
}
