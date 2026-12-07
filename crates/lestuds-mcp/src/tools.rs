//! MCP tool definitions and their mapping onto the loopback API.
//!
//! The default surface reads and proposes. Accepting or dismissing a review
//! decision is opt-in through `allow_review_actions` in `config.json`; when the
//! flag is false those three tools are absent from `tools/list` and unknown to
//! `tools/call`.

use lestuds_store::{SUGGESTIONS_PER_RUN, VERDICTS_PER_RUN};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::client::{ApiClient, ApiError};

/// Prefix for the error returned when a tool is absent or unknown.
const UNKNOWN_TOOL: &str = "unknown tool";

/// Largest suggestion batch accepted in one call, mirrored by `maxItems`.
const MAX_SUGGESTION_ITEMS: usize = SUGGESTIONS_PER_RUN as usize;

/// Largest verdict batch accepted in one call, mirrored by `maxItems`.
const MAX_VERDICT_ITEMS: usize = VERDICTS_PER_RUN as usize;

/// One MCP tool advertised by `tools/list`.
#[derive(Debug, Serialize)]
pub struct ToolDefinition {
    /// Stable tool name.
    pub name: &'static str,
    /// What the tool does.
    pub description: &'static str,
    /// JSON Schema for the arguments object.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

/// A tool-call failure that is not an API response.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    /// The arguments did not match the tool schema or the API's rules.
    #[error("invalid params: {0}")]
    InvalidParams(String),

    /// The loopback API failed.
    #[error(transparent)]
    Api(Box<ApiError>),
}

impl From<ApiError> for ToolError {
    fn from(error: ApiError) -> Self {
        Self::Api(Box::new(error))
    }
}

impl ToolError {
    fn invalid(detail: impl Into<String>) -> Self {
        Self::InvalidParams(detail.into())
    }
}

/// The tool registry: schemas plus the API client they call.
#[derive(Debug)]
pub struct ToolRegistry {
    client: ApiClient,
    allow_review_actions: bool,
}

impl ToolRegistry {
    /// Build a registry for `client`; review-action tools are enabled by `allow_review_actions`.
    #[must_use]
    pub const fn new(client: ApiClient, allow_review_actions: bool) -> Self {
        Self {
            client,
            allow_review_actions,
        }
    }

    /// The tools this server advertises, in stable order.
    #[must_use]
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut tools = read_tools();
        if self.allow_review_actions {
            tools.extend(review_tools());
        }
        tools
    }

    /// Call one tool, returning the API's JSON response.
    ///
    /// # Errors
    ///
    /// Returns [`ToolError::InvalidParams`] for schema or local validation
    /// failures and [`ToolError::Api`] when the loopback API fails.
    pub fn call(&self, name: &str, arguments: &Value) -> Result<Value, ToolError> {
        match name {
            "list_sections" => self.list_sections(arguments),
            "search_items" => self.search_items(arguments),
            "get_item_content" => self.get_item_content(arguments),
            "add_item" => self.add_item(arguments),
            "submit_suggestions" => self.submit_suggestions(arguments),
            "submit_audit" => self.submit_audit(arguments),
            "list_review_queue" => self.list_review_queue(arguments),
            "accept_suggestion" if self.allow_review_actions => self.accept_suggestion(arguments),
            "accept_verdict" if self.allow_review_actions => self.accept_verdict(arguments),
            "dismiss_verdict" if self.allow_review_actions => self.dismiss_verdict(arguments),
            _ => Err(ToolError::invalid(format!("{UNKNOWN_TOOL} {name:?}"))),
        }
    }

    fn list_sections(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &[])?;
        self.client.get("/api/v1/sections").map_err(Into::into)
    }

    fn search_items(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["query", "limit"])?;
        let query = required_str(arguments, "query")?.trim();
        if query.is_empty() {
            return Err(ToolError::invalid("query must not be empty"));
        }
        let limit = optional_u32(arguments, "limit")?;
        if limit.is_some_and(|limit| !(1..=500).contains(&limit)) {
            return Err(ToolError::invalid("limit must be between 1 and 500"));
        }
        let mut query = vec![("q", query.to_string())];
        if let Some(limit) = limit {
            query.push(("limit", limit.to_string()));
        }
        self.client
            .get_query("/api/v1/items", &query)
            .map_err(Into::into)
    }

    fn get_item_content(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["item_id"])?;
        let item_id = required_item_id(arguments, "item_id")?;
        self.client
            .get(&format!("/api/v1/items/{item_id}/content"))
            .map_err(Into::into)
    }

    fn add_item(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(
            arguments,
            &[
                "url",
                "title",
                "byline",
                "site",
                "medium",
                "est_minutes",
                "total_minutes",
                "section_id",
                "section_name",
            ],
        )?;
        let url = optional_str(arguments, "url")?;
        let title = optional_str(arguments, "title")?;
        if url.is_none() && title.is_none() {
            return Err(ToolError::invalid("supply a url or a title"));
        }
        let section_id = optional_uuid(arguments, "section_id")?;
        let section_name = optional_str(arguments, "section_name")?;
        if section_id.is_some() && section_name.is_some() {
            return Err(ToolError::invalid(
                "supply either section_id or section_name, not both",
            ));
        }
        let medium = optional_str(arguments, "medium")?;
        if let Some(medium) = medium {
            require_enum(
                "medium",
                medium,
                &[
                    "article", "paper", "video", "book", "project", "course", "podcast",
                ],
            )?;
        }
        let est_minutes = optional_u32(arguments, "est_minutes")?;
        if est_minutes == Some(0) {
            return Err(ToolError::invalid("est_minutes must be greater than zero"));
        }
        let total_minutes = optional_u32(arguments, "total_minutes")?;

        let mut body = Map::new();
        copy_optional(&mut body, "url", url);
        copy_optional(&mut body, "title", title);
        copy_optional(&mut body, "byline", optional_str(arguments, "byline")?);
        copy_optional(&mut body, "site", optional_str(arguments, "site")?);
        copy_optional(&mut body, "medium", medium);
        copy_optional(&mut body, "est_minutes", est_minutes.map(Value::from));
        copy_optional(&mut body, "total_minutes", total_minutes.map(Value::from));
        copy_optional(&mut body, "section_id", section_id);
        copy_optional(&mut body, "section_name", section_name);
        self.client
            .post("/api/v1/items", &Value::Object(body))
            .map_err(Into::into)
    }

    fn submit_suggestions(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["run_id", "section_id", "items"])?;
        let run_id = optional_uuid(arguments, "run_id")?;
        let section_id = optional_uuid(arguments, "section_id")?;
        if run_id.is_none() && section_id.is_none() {
            return Err(ToolError::invalid("supply a run_id or a section_id"));
        }
        let items = required_array(arguments, "items")?;
        if items.is_empty() {
            return Err(ToolError::invalid("items must not be empty"));
        }
        if items.len() > MAX_SUGGESTION_ITEMS {
            return Err(ToolError::invalid(format!(
                "items must contain at most {MAX_SUGGESTION_ITEMS} entries"
            )));
        }
        for item in items {
            validate_suggestion(item)?;
        }

        let mut body = Map::new();
        copy_optional(&mut body, "run_id", run_id);
        copy_optional(&mut body, "section_id", section_id);
        body.insert("items".to_string(), Value::Array(items.to_vec()));
        self.client
            .post("/api/v1/suggestions", &Value::Object(body))
            .map_err(Into::into)
    }

    fn submit_audit(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["run_id", "verdicts"])?;
        let run_id = required_uuid(arguments, "run_id")?;
        let verdicts = required_array(arguments, "verdicts")?;
        if verdicts.is_empty() {
            return Err(ToolError::invalid("verdicts must not be empty"));
        }
        if verdicts.len() > MAX_VERDICT_ITEMS {
            return Err(ToolError::invalid(format!(
                "verdicts must contain at most {MAX_VERDICT_ITEMS} entries"
            )));
        }
        for verdict in verdicts {
            validate_verdict(verdict)?;
        }
        let body = json!({"run_id": run_id, "verdicts": verdicts});
        self.client
            .post("/api/v1/audits", &body)
            .map_err(Into::into)
    }

    fn list_review_queue(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["status"])?;
        match optional_str(arguments, "status")? {
            Some(status) if !matches!(status, "pending" | "all") => {
                Err(ToolError::invalid("status must be \"pending\" or \"all\""))
            }
            Some(status) => self
                .client
                .get_query("/api/v1/reviews", &[("status", status.to_string())])
                .map_err(Into::into),
            None => self.client.get("/api/v1/reviews").map_err(Into::into),
        }
    }

    fn accept_suggestion(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["suggestion_id"])?;
        let suggestion_id = required_uuid(arguments, "suggestion_id")?;
        self.client
            .post_empty(&format!("/api/v1/suggestions/{suggestion_id}/accept"))
            .map_err(Into::into)
    }

    fn accept_verdict(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["verdict_id", "confirm"])?;
        let verdict_id = required_uuid(arguments, "verdict_id")?;
        let confirm = optional_bool(arguments, "confirm")?.unwrap_or(false);
        self.client
            .post(
                &format!("/api/v1/verdicts/{verdict_id}/accept"),
                &json!({"confirm": confirm}),
            )
            .map_err(Into::into)
    }

    fn dismiss_verdict(&self, arguments: &Value) -> Result<Value, ToolError> {
        let arguments = object(arguments)?;
        ensure_only(arguments, &["verdict_id"])?;
        let verdict_id = required_uuid(arguments, "verdict_id")?;
        self.client
            .post_empty(&format!("/api/v1/verdicts/{verdict_id}/dismiss"))
            .map_err(Into::into)
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one flat schema table is easier to audit than seven split constructors"
)]
fn read_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "list_sections",
            "List the non-archived sections in display order.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false,
            }),
        ),
        tool(
            "search_items",
            "Search item titles and extracted bodies with bm25 relevance.",
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "minLength": 1},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500},
                },
                "required": ["query"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "get_item_content",
            "Read the stored readable text and raw HTML for one item.",
            json!({
                "type": "object",
                "properties": {"item_id": {"type": "string", "minLength": 1}},
                "required": ["item_id"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "add_item",
            "Capture a URL or create a manual item. Supply a URL or a title.",
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "minLength": 1},
                    "title": {"type": "string", "minLength": 1},
                    "byline": {"type": "string"},
                    "site": {"type": "string"},
                    "medium": {
                        "type": "string",
                        "enum": ["article", "paper", "video", "book", "project", "course", "podcast"],
                    },
                    "est_minutes": {"type": "integer", "minimum": 1},
                    "total_minutes": {"type": "integer", "minimum": 0},
                    "section_id": {"type": "string", "format": "uuid"},
                    "section_name": {"type": "string", "minLength": 1},
                },
                "additionalProperties": false,
                "anyOf": [{"required": ["url"]}, {"required": ["title"]}],
            }),
        ),
        tool(
            "submit_suggestions",
            "Propose refresh items for a running run or directly for a section.",
            json!({
                "type": "object",
                "properties": {
                    "run_id": {"type": "string", "format": "uuid"},
                    "section_id": {"type": "string", "format": "uuid"},
                    "items": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_SUGGESTION_ITEMS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "url": {"type": "string", "minLength": 1},
                                "title": {"type": "string", "minLength": 1},
                                "medium": {
                                    "type": "string",
                                    "enum": ["article", "paper", "video", "book", "project", "course", "podcast"],
                                },
                                "est_minutes": {"type": "integer", "minimum": 1},
                                "rationale": {"type": "string", "minLength": 1},
                                "source": {"type": "string"},
                                "discovered_at": {"type": "string"},
                            },
                            "required": ["url", "title", "medium", "rationale"],
                            "additionalProperties": false,
                        },
                    },
                },
                "required": ["items"],
                "additionalProperties": false,
                "anyOf": [{"required": ["run_id"]}, {"required": ["section_id"]}],
            }),
        ),
        tool(
            "submit_audit",
            "Record freshness verdicts for a running audit run.",
            json!({
                "type": "object",
                "properties": {
                    "run_id": {"type": "string", "format": "uuid"},
                    "verdicts": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_VERDICT_ITEMS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "item_id": {"type": "string", "format": "uuid"},
                                "grade": {
                                    "type": "string",
                                    "enum": ["fresh", "dated", "superseded", "broken"],
                                },
                                "reason": {"type": "string", "minLength": 1},
                                "replacement_url": {"type": "string", "minLength": 1},
                                "proposed_action": {
                                    "type": "string",
                                    "enum": ["none", "archive", "delete", "replace"],
                                },
                            },
                            "required": ["item_id", "grade", "reason", "proposed_action"],
                            "additionalProperties": false,
                            "if": {
                                "properties": {"proposed_action": {"const": "replace"}},
                                "required": ["proposed_action"],
                            },
                            "then": {"required": ["replacement_url"]},
                        },
                    },
                },
                "required": ["run_id", "verdicts"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "list_review_queue",
            "List pending refresh suggestions and audit verdicts, oldest first.",
            json!({
                "type": "object",
                "properties": {
                    "status": {
                        "type": "string",
                        "enum": ["pending", "all"],
                        "default": "pending",
                    },
                },
                "additionalProperties": false,
            }),
        ),
    ]
}

fn review_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "accept_suggestion",
            "Accept a pending refresh suggestion and queue its item.",
            json!({
                "type": "object",
                "properties": {
                    "suggestion_id": {"type": "string", "format": "uuid"},
                },
                "required": ["suggestion_id"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "accept_verdict",
            "Apply a pending audit verdict; deletion requires confirm=true.",
            json!({
                "type": "object",
                "properties": {
                    "verdict_id": {"type": "string", "format": "uuid"},
                    "confirm": {"type": "boolean", "default": false},
                },
                "required": ["verdict_id"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "dismiss_verdict",
            "Dismiss a pending audit verdict without applying its action.",
            json!({
                "type": "object",
                "properties": {
                    "verdict_id": {"type": "string", "format": "uuid"},
                },
                "required": ["verdict_id"],
                "additionalProperties": false,
            }),
        ),
    ]
}

const fn tool(
    name: &'static str,
    description: &'static str,
    input_schema: Value,
) -> ToolDefinition {
    ToolDefinition {
        name,
        description,
        input_schema,
    }
}

fn object(arguments: &Value) -> Result<&Map<String, Value>, ToolError> {
    arguments
        .as_object()
        .ok_or_else(|| ToolError::invalid("arguments must be a JSON object"))
}

fn required_str<'a>(arguments: &'a Map<String, Value>, key: &str) -> Result<&'a str, ToolError> {
    match arguments.get(key).and_then(Value::as_str) {
        Some(value) if !value.trim().is_empty() => Ok(value),
        Some(_) => Err(ToolError::invalid(format!("{key} must not be empty"))),
        None => Err(ToolError::invalid(format!("{key} is required"))),
    }
}

fn optional_str<'a>(
    arguments: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value)),
        Some(Value::String(_)) => Err(ToolError::invalid(format!("{key} must not be empty"))),
        Some(_) => Err(ToolError::invalid(format!("{key} must be a string"))),
    }
}

/// A required id for a route that only accepts a canonical UUID.
fn required_uuid<'a>(arguments: &'a Map<String, Value>, key: &str) -> Result<&'a str, ToolError> {
    let id = required_str(arguments, key)?;
    if is_canonical_uuid(id) {
        Ok(id)
    } else {
        Err(ToolError::invalid(format!("{key} must be a UUID")))
    }
}

/// An optional id for a route that only accepts a canonical UUID.
fn optional_uuid<'a>(
    arguments: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, ToolError> {
    match optional_str(arguments, key)? {
        Some(id) if is_canonical_uuid(id) => Ok(Some(id)),
        Some(_) => Err(ToolError::invalid(format!("{key} must be a UUID"))),
        None => Ok(None),
    }
}

/// A required item id. Item routes accept a full UUID or an unambiguous hex prefix.
fn required_item_id<'a>(
    arguments: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, ToolError> {
    let id = required_str(arguments, key)?;
    if is_canonical_uuid(id) || is_uuid_prefix(id) {
        Ok(id)
    } else {
        Err(ToolError::invalid(format!(
            "{key} must be a UUID or hex UUID prefix"
        )))
    }
}

fn is_canonical_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn is_uuid_prefix(value: &str) -> bool {
    let compact = value.bytes().filter(|byte| *byte != b'-').count();
    (1..36).contains(&compact)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn optional_u32(arguments: &Map<String, Value>, key: &str) -> Result<Option<u32>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let number = value.as_u64().ok_or_else(|| {
                ToolError::invalid(format!("{key} must be a non-negative integer"))
            })?;
            u32::try_from(number)
                .map(Some)
                .map_err(|_| ToolError::invalid(format!("{key} is too large")))
        }
    }
}

fn optional_bool(arguments: &Map<String, Value>, key: &str) -> Result<Option<bool>, ToolError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolError::invalid(format!("{key} must be a boolean"))),
    }
}

fn required_array<'a>(
    arguments: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a [Value], ToolError> {
    match arguments.get(key) {
        Some(Value::Array(values)) => Ok(values),
        Some(_) => Err(ToolError::invalid(format!("{key} must be an array"))),
        None => Err(ToolError::invalid(format!("{key} is required"))),
    }
}

fn require_enum(key: &str, value: &str, allowed: &[&str]) -> Result<(), ToolError> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(ToolError::invalid(format!(
            "{key} must be one of {}",
            allowed.join(", ")
        )))
    }
}

fn copy_optional<T: Into<Value>>(body: &mut Map<String, Value>, key: &str, value: Option<T>) {
    if let Some(value) = value {
        body.insert(key.to_string(), value.into());
    }
}

fn ensure_only(arguments: &Map<String, Value>, allowed: &[&str]) -> Result<(), ToolError> {
    for key in arguments.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ToolError::invalid(format!("unknown field {key:?}")));
        }
    }
    Ok(())
}

fn validate_suggestion(item: &Value) -> Result<(), ToolError> {
    let Some(item) = item.as_object() else {
        return Err(ToolError::invalid("each suggestion must be an object"));
    };
    ensure_only(
        item,
        &[
            "url",
            "title",
            "medium",
            "est_minutes",
            "rationale",
            "source",
            "discovered_at",
        ],
    )?;
    required_str(item, "url")?;
    required_str(item, "title")?;
    let medium = required_str(item, "medium")?;
    require_enum(
        "medium",
        medium,
        &[
            "article", "paper", "video", "book", "project", "course", "podcast",
        ],
    )?;
    required_str(item, "rationale")?;
    if optional_u32(item, "est_minutes")? == Some(0) {
        return Err(ToolError::invalid("est_minutes must be greater than zero"));
    }
    if item.contains_key("source") {
        optional_str(item, "source")?;
    }
    if item.contains_key("discovered_at") {
        optional_str(item, "discovered_at")?;
    }
    Ok(())
}

fn validate_verdict(verdict: &Value) -> Result<(), ToolError> {
    let Some(verdict) = verdict.as_object() else {
        return Err(ToolError::invalid("each verdict must be an object"));
    };
    ensure_only(
        verdict,
        &[
            "item_id",
            "grade",
            "reason",
            "replacement_url",
            "proposed_action",
        ],
    )?;
    required_uuid(verdict, "item_id")?;
    let grade = required_str(verdict, "grade")?;
    require_enum("grade", grade, &["fresh", "dated", "superseded", "broken"])?;
    required_str(verdict, "reason")?;
    let action = required_str(verdict, "proposed_action")?;
    require_enum(
        "proposed_action",
        action,
        &["none", "archive", "delete", "replace"],
    )?;
    let replacement = optional_str(verdict, "replacement_url")?;
    if action == "replace" && replacement.is_none() {
        return Err(ToolError::invalid(
            "replacement_url is required for a replace verdict",
        ));
    }
    Ok(())
}
