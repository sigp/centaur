//! The three Code Mode tools an agent sees, and how their results render.
//!
//! api-rs serves them over MCP and the brain registers them as native
//! nanocode tools; both use these definitions and renderers so the model sees
//! the same contract either way.

use serde_json::{Value, json};

pub const SEARCH: &str = "centaur_catalog_search";
pub const LOAD: &str = "centaur_catalog_load";
pub const EXECUTE: &str = "centaur_execute";

/// Guidance for the model, given as MCP server instructions or as developer
/// instructions in the brain.
pub const INSTRUCTIONS: &str = concat!(
    "Centaur Code Mode exposes a large, dynamic connector catalog through a few tools. ",
    "Whenever a task involves an external service, private or current data, an external ",
    "action, or a service URL, first call `centaur_catalog_search` with the relevant ",
    "service names, URLs, domains and action; results include each function's ",
    "signature. Load a connector's full TypeScript declarations with ",
    "`centaur_catalog_load` when the one-line signature is not enough. Then call ",
    "connectors by writing JavaScript for `centaur_execute`: `code` is the body of an ",
    "async function, call connectors as ",
    "`await tools.<connector>.<function>(args)`, run independent calls together with ",
    "`Promise.all` or `Promise.allSettled` in one cell instead of several tool calls, ",
    "and `return` the JSON-serializable value you want back. `console.log` output is ",
    "returned with the result. A cell has no `fetch`, no module imports, no file access ",
    "and no state between calls, and is limited to 10 minutes, 1000 calls and 8 concurrent ",
    "calls."
);

/// One tool: its name, description and JSON Schema for its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

impl ToolSpec {
    /// As an MCP `tools/list` entry.
    #[must_use]
    pub fn mcp(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema,
        })
    }
}

/// The search, load and execute tools, in that order.
#[must_use]
pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: SEARCH,
            description: concat!(
                "Search Centaur's live connector catalog. The catalog is large and dynamic, so ",
                "search whenever a task involves an external service, private or current data, an ",
                "external action, or a service URL; include service names, URLs, domains and the ",
                "requested action as terms. Results include each function's signature. Load a ",
                "connector's full TypeScript declarations with `centaur_catalog_load` when needed."
            ),
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "minLength": 1},
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Maximum number of results (default 8).",
                    },
                },
            }),
        },
        ToolSpec {
            name: LOAD,
            description: concat!(
                "Load a connector's full TypeScript declarations and JSDoc, for a connector found ",
                "with `centaur_catalog_search`. Use it when the one-line signature from search is ",
                "not enough to call the connector correctly."
            ),
            input_schema: json!({
                "type": "object",
                "required": ["tool"],
                "additionalProperties": false,
                "properties": {
                    "tool": {"type": "string", "minLength": 1},
                },
            }),
        },
        ToolSpec {
            name: EXECUTE,
            description: concat!(
                "Run one JavaScript cell against Centaur's connectors. `code` is the body of ",
                "an async function: call connectors as `await tools.<connector>.<function>(args)`, ",
                "run independent calls together with `Promise.all` or `Promise.allSettled` in the ",
                "same cell instead of several tool calls, and `return` a JSON-serializable value, ",
                "which becomes the result. `console.log` output is returned too. There is no ",
                "`fetch`, no module imports, no file access and no state between cells. A cell is ",
                "limited to 10 minutes, 1000 calls and 8 concurrent calls."
            ),
            input_schema: json!({
                "type": "object",
                "required": ["code"],
                "additionalProperties": false,
                "properties": {
                    "code": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Async function body; `return` value is the cell result.",
                    },
                },
            }),
        },
    ]
}

/// A rendered tool result: the text the model reads, whether it is an error,
/// and the structured value MCP clients may use.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub text: String,
    pub is_error: bool,
    pub structured: Option<Value>,
}

impl Rendered {
    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            structured: None,
        }
    }
}

/// A search response (`{results, catalog_revision}`), shown as pretty JSON.
#[must_use]
pub fn render_search(body: Value) -> Rendered {
    Rendered {
        text: serde_json::to_string_pretty(&body).unwrap_or_else(|_| body.to_string()),
        is_error: false,
        structured: Some(body),
    }
}

/// A load response (`{tool, description, brief}`): the description, then the
/// declarations.
#[must_use]
pub fn render_load(body: &Value) -> Rendered {
    let text = ["description", "brief"]
        .iter()
        .filter_map(|field| body.get(field).and_then(Value::as_str).map(str::trim))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Rendered {
        text,
        is_error: false,
        structured: None,
    }
}

/// The error for a connector a load could not find.
#[must_use]
pub fn render_unknown_tool(tool: &str) -> Rendered {
    Rendered::error(format!(
        "Unknown or unavailable tool {tool}. Use centaur_catalog_search to discover available tools."
    ))
}

/// A cell response (`{ok, result?, error?, logs, calls?}`). A failed cell is an
/// error result carrying its message, the failing tool, its stack, the logs,
/// and a compact summary of the host-recorded tool calls.
pub fn render_exec(body: Value) -> Result<Rendered, serde_json::Error> {
    let response: ExecOutcome = serde_json::from_value(body)?;
    if response.ok {
        let mut text = match response.result.as_ref() {
            Some(result) => serde_json::to_string_pretty(result)?,
            None => "null".to_owned(),
        };
        append_logs(&mut text, &response.logs);
        append_calls(&mut text, &response.calls);
        let mut structured = json!({
            "result": response.result,
            "logs": response.logs,
        });
        if !response.calls.is_empty() {
            structured["calls"] = json!(
                response
                    .calls
                    .iter()
                    .take(MAX_RENDERED_CALLS)
                    .map(format_call_line)
                    .collect::<Vec<_>>()
            );
        }
        return Ok(Rendered {
            text,
            is_error: false,
            structured: Some(structured),
        });
    }
    let failure = response.error.unwrap_or_default();
    let mut text = if failure.message.is_empty() {
        "Code Mode cell failed".to_owned()
    } else {
        failure.message
    };
    for extra in [
        failure.tool.map(|tool| format!("tool: {tool}")),
        failure.stack,
    ]
    .into_iter()
    .flatten()
    {
        text.push_str(&format!("\n\n{extra}"));
    }
    append_logs(&mut text, &response.logs);
    append_calls(&mut text, &response.calls);
    Ok(Rendered::error(text))
}

const MAX_RENDERED_CALLS: usize = 40;
const MAX_RENDERED_SUBITEMS: usize = 3;
const MAX_CALL_ERROR_CHARS: usize = 160;
const MAX_URL_PATH_CHARS: usize = 128;
const MAX_STEP_LOG_CHARS: usize = 4096;

fn append_logs(text: &mut String, logs: &[String]) {
    if logs.is_empty() {
        return;
    }
    text.push_str("\n\nlogs:\n");
    text.push_str(&logs.join("\n"));
}

fn append_calls(text: &mut String, calls: &[ExecCall]) {
    if calls.is_empty() {
        return;
    }
    text.push_str("\n\ncalls:\n");
    let mut lines: Vec<String> = calls
        .iter()
        .take(MAX_RENDERED_CALLS)
        .map(|call| format!("- {}", format_call_line(call)))
        .collect();
    if calls.len() > MAX_RENDERED_CALLS {
        lines.push(format!(
            "- ... (+{} more calls)",
            calls.len() - MAX_RENDERED_CALLS
        ));
    }
    let joined = lines.join("\n");
    text.push_str(&truncate_chars(&joined, MAX_STEP_LOG_CHARS));
}

fn format_call_line(call: &ExecCall) -> String {
    let tool = if call.tool.trim().is_empty() {
        "unknown"
    } else {
        call.tool.trim()
    };
    let status = if call.ok { "ok" } else { "err" };
    let mut line = format!("{tool} {status} {}ms", call.ms);
    if !call.requests.is_empty() {
        let mut parts: Vec<String> = call
            .requests
            .iter()
            .take(MAX_RENDERED_SUBITEMS)
            .map(format_request)
            .collect();
        if call.requests.len() > MAX_RENDERED_SUBITEMS {
            parts.push(format!("+{} more", call.requests.len() - MAX_RENDERED_SUBITEMS));
        }
        line.push_str(" [");
        line.push_str(&parts.join(", "));
        line.push(']');
    }
    if !call.files.is_empty() {
        let mut parts: Vec<String> = call
            .files
            .iter()
            .take(MAX_RENDERED_SUBITEMS)
            .map(|f| {
                format!(
                    "{} {}",
                    f.op.trim(),
                    truncate_chars(f.path.trim(), MAX_URL_PATH_CHARS)
                )
            })
            .collect();
        if call.files.len() > MAX_RENDERED_SUBITEMS {
            parts.push(format!("+{} more", call.files.len() - MAX_RENDERED_SUBITEMS));
        }
        line.push_str(" {");
        line.push_str(&parts.join(", "));
        line.push('}');
    }
    if let Some(error) = call
        .error
        .as_deref()
        .map(collapse_whitespace)
        .filter(|s| !s.is_empty())
    {
        line.push_str(": ");
        line.push_str(&truncate_chars(&error, MAX_CALL_ERROR_CHARS));
    }
    line
}

fn format_request(req: &ExecRequestRecord) -> String {
    let method = if req.method.trim().is_empty() {
        "REQ"
    } else {
        req.method.trim()
    };
    let target = truncate_chars(url_path(&req.url), MAX_URL_PATH_CHARS);
    match (req.status, req.error.as_deref().map(str::trim).filter(|s| !s.is_empty())) {
        (Some(code), _) => format!("{method} {target} {code}"),
        (None, Some(_)) => format!("{method} {target} err"),
        (None, None) => format!("{method} {target}"),
    }
}

fn url_path(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_scheme) = trimmed.split_once("://").map(|(_, rest)| rest) {
        if let Some(idx) = after_scheme.find('/') {
            let path = &after_scheme[idx..];
            return path.split('?').next().unwrap_or(path);
        }
        return "/";
    }
    trimmed.split('?').next().unwrap_or(trimmed)
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn deserialize_calls<'de, D>(deserializer: D) -> Result<Vec<ExecCall>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(value) = <Option<Value> as serde::Deserialize>::deserialize(deserializer)? else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Ok(Vec::new());
    };
    Ok(items
        .iter()
        .filter_map(|item| serde_json::from_value::<ExecCall>(item.clone()).ok())
        .collect())
}

#[derive(serde::Deserialize)]
struct ExecOutcome {
    ok: bool,
    result: Option<Value>,
    error: Option<ExecFailure>,
    #[serde(default)]
    logs: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_calls")]
    calls: Vec<ExecCall>,
}

#[derive(serde::Deserialize)]
struct ExecCall {
    #[serde(default)]
    tool: String,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    ms: u64,
    #[serde(default)]
    requests: Vec<ExecRequestRecord>,
    #[serde(default)]
    files: Vec<ExecFileRecord>,
}

#[derive(serde::Deserialize)]
struct ExecRequestRecord {
    #[serde(default)]
    method: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    status: Option<u16>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(serde::Deserialize)]
struct ExecFileRecord {
    #[serde(default)]
    op: String,
    #[serde(default)]
    path: String,
}

#[derive(Default, serde::Deserialize)]
struct ExecFailure {
    #[serde(default)]
    message: String,
    #[serde(default)]
    stack: Option<String>,
    #[serde(default)]
    tool: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_are_search_load_execute() {
        let names: Vec<_> = specs().iter().map(|spec| spec.name).collect();
        assert_eq!(names, [SEARCH, LOAD, EXECUTE]);
        assert_eq!(specs()[2].mcp()["inputSchema"]["required"], json!(["code"]));
    }

    #[test]
    fn renders_cells() {
        let ok = render_exec(json!({"ok": true, "result": {"a": 1}, "logs": ["hi"]})).unwrap();
        assert!(!ok.is_error);
        assert_eq!(ok.text, "{\n  \"a\": 1\n}\n\nlogs:\nhi");

        let failed = render_exec(json!({
            "ok": false,
            "error": {"message": "boom", "tool": "slack.channels"},
            "logs": [],
        }))
        .unwrap();
        assert!(failed.is_error);
        assert_eq!(failed.text, "boom\n\ntool: slack.channels");
    }

    #[test]
    fn renders_short_step_log_for_calls() {
        let ok = render_exec(json!({
            "ok": true,
            "result": {"count": 1},
            "logs": [],
            "calls": [
                {
                    "tool": "slipway.call",
                    "ok": true,
                    "ms": 113,
                    "requests": [
                        {"method": "POST", "url": "http://slipway.slipway.svc.cluster.local/api/v1/actions/code.list?foo=1", "status": 200, "ms": 110}
                    ]
                },
                {
                    "tool": "hand.exec",
                    "ok": false,
                    "ms": 42,
                    "error": "command exited 1\nwith details",
                    "requests": [],
                    "files": [{"op": "read", "path": "out.txt"}]
                }
            ]
        }))
        .unwrap();
        assert!(!ok.is_error);
        assert_eq!(
            ok.text,
            "{\n  \"count\": 1\n}\n\ncalls:\n- slipway.call ok 113ms [POST /api/v1/actions/code.list 200]\n- hand.exec err 42ms {read out.txt}: command exited 1 with details"
        );
        assert_eq!(
            ok.structured.unwrap()["calls"],
            json!([
                "slipway.call ok 113ms [POST /api/v1/actions/code.list 200]",
                "hand.exec err 42ms {read out.txt}: command exited 1 with details"
            ])
        );

        let failed = render_exec(json!({
            "ok": false,
            "error": {"message": "boom", "tool": "slipway.finding_file"},
            "logs": [],
            "calls": [
                {"tool": "slipway.finding_file", "ok": false, "ms": 25, "error": "invalid severity", "requests": []}
            ]
        }))
        .unwrap();
        assert!(failed.is_error);
        assert!(failed.text.ends_with("\n\ncalls:\n- slipway.finding_file err 25ms: invalid severity"));

        // Tolerates legacy/mock numeric `calls` without failing deserialization.
        let numeric = render_exec(json!({"ok": true, "result": 1, "logs": [], "calls": 3})).unwrap();
        assert_eq!(numeric.text, "1");
    }

    #[test]
    fn renders_loads() {
        let rendered = render_load(&json!({"description": "Slack", "brief": "declare ..."}));
        assert_eq!(rendered.text, "Slack\n\ndeclare ...");
    }
}
