//! LanguageTool HTTP API (v2): serde types and a blocking client.
//!
//! Verified against the self-hosted server (LanguageTool 6.8): `POST /check` takes
//! `application/x-www-form-urlencoded`; the response carries fields the swagger spec does not
//! list (`warnings`, `matches[].type`, `replacements[].type`, `detectedLanguage.confidence`),
//! so these types must never use `deny_unknown_fields`.
//! `offset`/`length` are UTF-16 code units: see [`crate::offsets`].

use serde::Deserialize;

/// Options sent with every `/check` call (built from [`crate::config::Config`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckOptions {
    /// `auto` or a code such as `en-US`.
    pub language: String,
    /// `default` or `picky`.
    pub level: Option<String>,
    pub mother_tongue: Option<String>,
    pub disabled_rules: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckResponse {
    pub software: Software,
    #[serde(default)]
    pub warnings: Option<Warnings>,
    pub language: Language,
    pub matches: Vec<Match>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Software {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Warnings {
    #[serde(default)]
    pub incomplete_results: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Language {
    pub name: String,
    pub code: String,
    pub detected_language: Option<DetectedLanguage>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLanguage {
    pub name: String,
    pub code: String,
    #[serde(default)]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub message: String,
    #[serde(default)]
    pub short_message: Option<String>,
    /// UTF-16 code units from the start of the checked text.
    pub offset: usize,
    /// UTF-16 code units.
    pub length: usize,
    pub replacements: Vec<Replacement>,
    pub sentence: String,
    pub rule: Option<Rule>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Replacement {
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub description: String,
    #[serde(default)]
    pub issue_type: Option<String>,
    pub category: Category,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LanguageInfo {
    pub name: String,
    pub code: String,
    pub long_code: String,
}

/// Blocking client. `base` is e.g. `http://192.168.1.19:1279/v2` (no trailing slash).
#[derive(Debug, Clone)]
pub struct Client {
    base: String,
    http: reqwest::blocking::Client,
}

impl Client {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_owned(),
            http: reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("failed to initialize HTTP client"),
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// `POST {base}/check` as a form. Non-2xx responses become errors carrying the body text.
    pub fn check(&self, text: &str, opts: &CheckOptions) -> anyhow::Result<CheckResponse> {
        let mut form = vec![("text", text), ("language", opts.language.as_str())];
        if let Some(level) = opts.level.as_deref().filter(|value| !value.is_empty()) {
            form.push(("level", level));
        }
        if let Some(mother_tongue) = opts
            .mother_tongue
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            form.push(("motherTongue", mother_tongue));
        }
        let disabled_rules = opts
            .disabled_rules
            .iter()
            .filter(|rule| !rule.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",");
        if !disabled_rules.is_empty() {
            form.push(("disabledRules", &disabled_rules));
        }
        let response = self
            .http
            .post(format!("{}/check", self.base))
            .form(&form)
            .send()?;
        let status = response.status();
        if !status.is_success() {
            anyhow::bail!(
                "LanguageTool /check returned {status}: {}",
                response.text()?
            );
        }
        Ok(response.json()?)
    }

    /// `GET {base}/languages`.
    pub fn languages(&self) -> anyhow::Result<Vec<LanguageInfo>> {
        Ok(self
            .http
            .get(format!("{}/languages", self.base))
            .send()?
            .error_for_status()?
            .json()?)
    }
}
