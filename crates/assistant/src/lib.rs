//! The Gradespace Sheets assistant: **Do** ([`work`]) and **Explain this**.
//!
//! The person selects a cell with a formula, or a chart, and asks what it does. The app describes
//! it as a [`Subject`]: the formula with the values its references hold, or the chart's type,
//! titles and series. [`explain`] sends that, never the rest of the workbook, to the service the
//! person chose, with their own key, and returns a short explanation in plain words. Nothing in
//! the workbook is changed: the reply is text to read. **Do** is different: it reads the open
//! sheets and returns a list of the app's own commands for the app to try and then run.
//!
//! The crate has no interface code. Tests pass a fake [`Transport`]; the app passes [`Live`].

#[cfg(not(target_arch = "wasm32"))]
pub mod keys;
#[cfg(not(target_arch = "wasm32"))]
pub mod live;
pub mod prompt;
pub mod work;

#[cfg(not(target_arch = "wasm32"))]
pub use live::Live;
pub use prompt::Prompt;

/// Who answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    #[serde(rename = "openai")]
    OpenAi,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Claude, Self::OpenAi];

    /// The name people know the service by.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
        }
    }

    /// The keychain account and settings value.
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "openai",
        }
    }
}

/// The most values sent for one reference or one series. A longer range is sent as its first
/// values and a count, which is enough to explain what it holds.
pub const MAX_VALUES: usize = 40;

/// One reference in a formula and what it holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// As written in the formula's sheet: `B2`, `Sheet2!A1:A10`.
    pub reference: String,
    /// The values shown, row by row, at most [`MAX_VALUES`].
    pub values: Vec<String>,
    /// How many cells the reference covers.
    pub cells: usize,
}

/// One series of a chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    pub name: String,
    /// The labels along the axis, at most [`MAX_VALUES`].
    pub categories: Vec<String>,
    /// The values plotted, at most [`MAX_VALUES`].
    pub values: Vec<String>,
    /// How many points the series has.
    pub points: usize,
}

/// What is being explained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Formula {
        sheet: String,
        cell: String,
        /// With its leading `=`.
        formula: String,
        /// What the cell shows now.
        result: String,
        /// The column and row headings next to the cell, when it has any, so "B7" can be called
        /// "the total for March".
        label: Option<String>,
        inputs: Vec<Input>,
    },
    Chart {
        sheet: String,
        /// "clustered column", "line", "pie" and so on.
        kind: String,
        title: Option<String>,
        x_title: Option<String>,
        y_title: Option<String>,
        series: Vec<Series>,
    },
}

impl Subject {
    /// A few words naming it for the panel: "the formula in B7", "the chart Sales by month".
    pub fn name(&self) -> String {
        match self {
            Self::Formula { cell, .. } => format!("the formula in {cell}"),
            Self::Chart { title: Some(title), .. } if !title.trim().is_empty() => format!("the chart {}", title.trim()),
            Self::Chart { kind, .. } => format!("this {kind} chart"),
        }
    }
}

/// Why a request gave nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No key is saved for the chosen service.
    NoKey,
    /// The service refused the key.
    Unauthorised,
    /// Too many requests, or the account is out of credit.
    RateLimited,
    /// The service declined to answer this request.
    Refused,
    /// The request did not get there or back.
    Network(String),
    /// The answer ran out of room before it was finished.
    CutOff,
    /// The answer could not be used.
    BadReply(String),
}

impl Error {
    /// A sentence for the panel.
    pub fn message(&self) -> &'static str {
        match self {
            Self::NoKey => "No key is saved for this service yet. Add yours under Key in this panel.",
            Self::Unauthorised => "The service did not accept the key. Check it under Key in this panel.",
            Self::RateLimited => "The service is busy or the account has reached its limit. Try again in a minute.",
            Self::Refused => "The service declined to answer this request.",
            Self::Network(_) => "Could not reach the service. Check the internet connection and try again.",
            Self::BadReply(_) => "The answer could not be read. Try again.",
            Self::CutOff => "The answer was too long and was cut off. Try again.",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(detail) | Self::BadReply(detail) if !detail.is_empty() => write!(f, "{} ({detail})", self.message()),
            _ => f.write_str(self.message()),
        }
    }
}

impl std::error::Error for Error {}

/// An API key. It is never printed: `Debug` shows a placeholder, and there is no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into().trim().to_owned())
    }

    /// The key itself, for the request header only.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The last four characters, so a saved key can be told from another without showing it.
    pub fn ending(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() < 12 {
            return String::new();
        }
        chars[chars.len() - 4..].iter().collect()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// Sends one prompt and returns the reply's text.
pub trait Transport: Send + Sync {
    fn send(&self, provider: Provider, key: &Secret, prompt: &Prompt) -> Result<String, Error>;
}

/// A saved key, if there is one.
pub type KeyStoreKey<'a> = Option<&'a Secret>;

/// Where keys are kept. The app uses the operating system's keychain ([`keys::Keychain`]); tests
/// use one in memory.
pub trait KeyStore: Send + Sync {
    fn read(&self, provider: Provider) -> Result<Option<Secret>, String>;
    fn store(&self, provider: Provider, key: &Secret) -> Result<(), String>;
    fn remove(&self, provider: Provider) -> Result<(), String>;
}

/// What one request asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Explain the subject. `question` is a follow-up the person typed, or empty.
    Explain { subject: Subject, question: String },
    /// Work on the workbook. Sent with [`work::run`], which reads its reply.
    Work(Box<work::Work>),
    /// A tiny request that proves the key works.
    Ping,
}

/// Sends `task` with `key` and returns the explanation as plain paragraphs.
pub fn run(transport: &dyn Transport, provider: Provider, key: Option<&Secret>, task: &Task) -> Result<String, Error> {
    let key = key.filter(|k| !k.is_empty()).ok_or(Error::NoKey)?;
    let reply = transport.send(provider, key, &prompt::build(task))?;
    match task {
        Task::Ping => Ok(String::new()),
        Task::Explain { .. } | Task::Work(_) => plain(&reply),
    }
}

/// The reply as plain paragraphs: code fences and Markdown emphasis and headings removed, as the
/// panel shows plain text.
pub fn plain(reply: &str) -> Result<String, Error> {
    let mut out = Vec::new();
    for line in reply.trim().lines() {
        let line = line.trim_end();
        if line.trim_start().starts_with("```") {
            continue;
        }
        let line = line.trim_start_matches('#').trim_start_matches(' ');
        out.push(line.replace("**", "").replace("__", ""));
    }
    let text = out.join("\n").trim().to_owned();
    if text.is_empty() { Err(Error::BadReply("empty".to_owned())) } else { Ok(text) }
}

/// How many words a request sends, for the question before sending.
pub fn words_sent(task: &Task) -> usize {
    let p = prompt::build(task);
    p.user.split_whitespace().count()
}

#[cfg(test)]
mod tests;
