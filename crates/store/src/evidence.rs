//! Reading an `evidence-run/v1` document: the schema gate, the secret gate and the counts.
//!
//! The document is Locus's: its `evidence-run` skill writes it, and
//! `contract/evidence-run.v1.schema.json` is a vendored copy of that skill's schema. Nothing
//! here is about a review; [`crate::entities::evidence_run`] holds the row it becomes.
//!
//! **The secret rules are a port of Locus's `evidence_common.py`, rule for rule.** Two tools
//! that disagreed about what a secret is would let one publish what the other refuses, so
//! `tests/fixtures/evidence/secret-cases.json` holds what the Python says about each case and
//! a test holds this to it.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::error::{Result, StoreError};

/// The only document version this build reads.
pub const SCHEMA_ID: &str = "evidence-run/v1";

/// The vendored schema, as the bytes whose sha256 `contract/README.md` pins.
pub const SCHEMA: &str = include_str!("../../../contract/evidence-run.v1.schema.json");

const REDACTED: &str = "[REDACTED]";

/// How many of a document's faults a refusal names. The first is usually the one that matters,
/// and a document of the wrong shape altogether has hundreds.
const FAULTS_NAMED: usize = 5;

static VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema: Value = serde_json::from_str(SCHEMA).expect("the vendored schema is JSON");
    jsonschema::validator_for(&schema).expect("the vendored schema compiles")
});

/// Refuse a document that does not follow `evidence-run/v1`, naming where and why.
pub(crate) fn check_schema(document: &Value) -> Result<()> {
    // Named first and alone: every other fault of a v2 document is noise beside this one.
    let version = document.get("schema").and_then(Value::as_str);
    if version != Some(SCHEMA_ID) {
        return Err(StoreError::NotTheEvidenceContract {
            at: "$.schema".to_string(),
            rule: format!(
                "it is {}, and this build reads only {SCHEMA_ID}",
                version.map_or("missing".to_string(), |v| format!("{v:?}"))
            ),
        });
    }

    let mut faults = VALIDATOR.iter_errors(document);
    let Some(first) = faults.next() else {
        return Ok(());
    };
    let mut rule = clipped(&first.to_string());
    for fault in faults.by_ref().take(FAULTS_NAMED - 1) {
        rule.push_str(&format!(
            "; {}: {}",
            json_path(&fault.instance_path().to_string()),
            clipped(&fault.to_string())
        ));
    }
    let more = faults.count();
    if more > 0 {
        rule.push_str(&format!("; and {more} more"));
    }
    Err(StoreError::NotTheEvidenceContract {
        at: json_path(&first.instance_path().to_string()),
        rule,
    })
}

/// A validator's message quotes the offending value, which can be a whole response body.
fn clipped(message: &str) -> String {
    const MOST: usize = 200;
    if message.chars().count() <= MOST {
        return message.to_string();
    }
    let head: String = message.chars().take(MOST).collect();
    format!("{head}…")
}

/// `/matrix/3/status` as `$.matrix[3].status`, the spelling the secret gate uses too.
fn json_path(pointer: &str) -> String {
    let mut path = "$".to_string();
    for part in pointer.split('/').skip(1) {
        let part = part.replace("~1", "/").replace("~0", "~");
        if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
            path.push_str(&format!("[{part}]"));
        } else {
            path.push_str(&format!(".{part}"));
        }
    }
    path
}

/// What a document says about itself, counted once at ingest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Counted {
    pub run_n: i64,
    pub head_sha: String,
    pub scope: String,
    pub decision: String,
    pub headline: String,
    pub criteria_total: i64,
    pub criteria_met: i64,
    pub drifts: i64,
    pub evidence_total: i64,
    pub rows_total: i64,
    pub rows_met: i64,
    pub rows_not_run: i64,
    pub open_blockers: i64,
    pub artifact_url: Option<String>,
}

/// Count a document [`check_schema`] has passed.
pub(crate) fn count(document: &Value) -> Result<Counted> {
    let runs = list(document, "runs");
    // The schema asks for at least one run and not for their order, and a reader of `runs[-1]`
    // depends on it. Locus's lint checks this; a document that skipped the lint is caught here.
    for (index, run) in runs.iter().enumerate() {
        if run["n"].as_i64() != Some(index as i64 + 1) {
            return Err(StoreError::NotTheEvidenceContract {
                at: format!("$.runs[{index}].n"),
                rule: format!("runs count 1, 2, 3 in order, and this is {}", run["n"]),
            });
        }
    }
    let last = runs.last().unwrap_or(&Value::Null);

    let having = |key: &str, field: &str, value: &str| {
        list(document, key)
            .iter()
            .filter(|item| item[field] == value)
            .count() as i64
    };
    let total = |key: &str| list(document, key).len() as i64;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();

    Ok(Counted {
        run_n: runs.len() as i64,
        head_sha: text(&document["run"]["head_sha"]),
        scope: text(&last["scope"]),
        decision: text(&document["verdict"]["decision"]),
        headline: text(&document["verdict"]["headline"]),
        criteria_total: total("acceptance"),
        criteria_met: having("acceptance", "status", "met"),
        drifts: total("trace_notes") - having("trace_notes", "kind", "consistent"),
        evidence_total: total("evidence"),
        rows_total: total("matrix"),
        rows_met: having("matrix", "status", "met"),
        rows_not_run: having("matrix", "status", "not_run"),
        open_blockers: list(document, "findings")
            .iter()
            .filter(|finding| finding["severity"] == "blocker" && is_open(finding))
            .count() as i64,
        artifact_url: document["run"]["artifact_url"].as_str().map(str::to_string),
    })
}

/// A finding with no status is open: the contract's default.
pub(crate) fn is_open(finding: &Value) -> bool {
    finding.get("status").is_none_or(|status| status == "open")
}

/// A collection of the document, or nothing where the contract lets it be absent.
pub(crate) fn list<'a>(document: &'a Value, key: &str) -> &'a [Value] {
    document[key].as_array().map_or(&[], Vec::as_slice)
}

/* ------------------------------------ secrets ------------------------------------ */

/// Header names whose value is a credential whatever it looks like.
const SECRET_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-auth-token",
    "x-csrf-token",
    "x-xsrf-token",
];

/// A key that names a secret. A prefix is free (`client_secret`), a suffix only where it still
/// names the secret (`password_confirmation`), so `token_type` and `password_policy` pass.
static SECRET_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(.*_)?(password|passwd|pwd|secret|api_?key|access_?token|refresh_?token|id_?token|",
        r"auth_?token|session_?id|bearer|private_?key|client_?secret|code_?verifier|",
        r"token|csrf_?token|xsrf_?token|otp|one_?time_?(code|password)|totp|mfa_?code|recovery_?code)",
        r"(_(confirmation|confirm|again|repeat|new|old|current|plain|value))?$",
    ))
    .expect("a valid pattern")
});

/// `key=value` inside a string: a form-encoded body, a URL's query, a log line.
static FORM_PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|[?&;\s])([A-Za-z0-9_.\-\[\]]+)=([^&\s#"']*)"#).expect("a valid pattern")
});

/// An OAuth code is a secret only beside its `state`: a bare `code=` is as often a discount.
static OAUTH_STATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[?&])state=").expect("a valid pattern"));

/// Values that are a credential wherever they appear.
static SECRET_VALUES: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("bearer token", r"(?i)\bBearer\s+[A-Za-z0-9\-._~+/]{12,}=*"),
        (
            "JWT",
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        ),
        ("basic auth", r"\bBasic\s+[A-Za-z0-9+/]{12,}=*"),
        ("GitHub token", r"\bgh[pousr]_[A-Za-z0-9]{20,}"),
        ("Linear key", r"\blin_(api|oauth)_[A-Za-z0-9]{20,}"),
        ("Anthropic key", r"\bsk-ant-[A-Za-z0-9_-]{20,}"),
        ("AWS key id", r"\bAKIA[0-9A-Z]{16}\b"),
        ("password in URL", r"://[^/\s:@]+:[^/\s@]+@"),
    ]
    .into_iter()
    .map(|(name, pattern)| (name, Regex::new(pattern).expect("a valid pattern")))
    .collect()
});

/// One place a document still holds a credential. Never the value itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFound {
    /// A JSON path: `$.evidence[3].http.request.headers.Authorization`.
    pub at: String,
    /// What kind: "a bearer token", "unredacted Cookie header".
    pub what: String,
}

/// Every place in `node` that still holds a credential.
pub fn find_secrets(node: &Value) -> Vec<SecretFound> {
    let mut found = Vec::new();
    look(node, "$", &mut found);
    found
}

fn look(node: &Value, path: &str, found: &mut Vec<SecretFound>) {
    let mut hit = |at: String, what: String| found.push(SecretFound { at, what });
    match node {
        Value::Object(fields) => {
            for (key, value) in fields {
                let here = format!("{path}.{key}");
                if let (true, Value::Object(headers)) = (key.eq_ignore_ascii_case("headers"), value)
                {
                    for name in secret_headers(headers) {
                        found.push(SecretFound {
                            at: format!("{here}.{name}"),
                            what: format!("unredacted {name} header"),
                        });
                    }
                }
                if value.is_string() && SECRET_KEY.is_match(key) && !is_redacted(value) {
                    found.push(SecretFound {
                        at: here.clone(),
                        what: format!("a value under the secret-like key '{key}'"),
                    });
                }
                look(value, &here, found);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                look(item, &format!("{path}[{index}]"), found);
            }
        }
        Value::String(text) => {
            for (name, pattern) in SECRET_VALUES.iter() {
                if pattern.is_match(text) {
                    hit(path.to_string(), format!("a {name}"));
                }
            }
            match json_in_string(text) {
                // A body captured as text is still a body: look inside as if it were parsed.
                Some(inner) => {
                    for nested in find_secrets(&inner) {
                        hit(
                            nested.at.replacen('$', &format!("{path}<json>"), 1),
                            nested.what,
                        );
                    }
                }
                None => {
                    for what in secret_pairs(text) {
                        hit(path.to_string(), what);
                    }
                }
            }
        }
        _ => {}
    }
}

fn secret_headers(headers: &Map<String, Value>) -> Vec<&String> {
    headers
        .iter()
        .filter(|(name, value)| {
            SECRET_HEADERS.contains(&name.to_lowercase().as_str()) && !is_redacted(value)
        })
        .map(|(name, _)| name)
        .collect()
}

fn is_redacted(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty() || text.starts_with(REDACTED),
        _ => false,
    }
}

/// The parsed value when a string holds a JSON object or array.
fn json_in_string(text: &str) -> Option<Value> {
    let text = text.trim();
    if !(text.starts_with(['{', '[']) && text.ends_with(['}', ']'])) {
        return None;
    }
    serde_json::from_str(text).ok()
}

/// Every `key=value` in `text` whose value is a credential, as what it is.
fn secret_pairs(text: &str) -> Vec<String> {
    let oauth = OAUTH_STATE.is_match(text);
    FORM_PAIR
        .captures_iter(text)
        .filter_map(|pair| {
            let (key, value) = (&pair[1], &pair[2]);
            if value.is_empty() || value.starts_with(REDACTED) || value.starts_with("%5BREDACTED") {
                return None;
            }
            // `user[password]` and `data.password` are both `password`.
            let name = match key.trim_end_matches(']').rsplit(['[', ']', '.']).next() {
                None | Some("") => key,
                Some(name) => name,
            };
            if SECRET_KEY.is_match(name) {
                Some(format!("a value for the form field '{key}'"))
            } else if oauth && name.eq_ignore_ascii_case("code") {
                Some("an OAuth authorization code".to_string())
            } else {
                None
            }
        })
        .collect()
}

/* --------------------------------- a re-run's plan --------------------------------- */

/// A row's status that a surgical re-run goes back for. `met` and `outside` are settled
/// unless a change touches the flow that showed them.
const OPEN_STATUSES: &[&str] = &["partial", "not_met", "diverges", "not_run"];

/// What a surgical re-run would repeat: Locus's `rerun.py plan`, ported so the stale banner
/// names what the worker will actually run. Rows and flows, each in the document's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RerunPlan {
    pub rows: Vec<String>,
    pub flows: Vec<String>,
}

/// `make_plan`, step for step. A flow is driven again when its `touches` match a changed
/// file (a flow that names none touches every file). Then, **in one pass in matrix order**,
/// a row is repeated when it is open, when an open finding cites it, or when one of its
/// flows (its own, and those of the items it cites) is being driven again; and a repeated
/// row puts all its flows on the list, which can bring later rows with it. M-3 brings
/// `f2-search`, and `f2-search` brings M-7, as `rerun.py` does.
pub fn rerun_plan(document: &Value, changed: &[String]) -> RerunPlan {
    let mut driven: std::collections::HashSet<String> = list(document, "flows")
        .iter()
        .filter(|flow| {
            let globs: Vec<&str> = list(flow, "touches")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if globs.is_empty() {
                return !changed.is_empty();
            }
            changed
                .iter()
                .any(|file| globs.iter().any(|glob| fnmatch(glob, file)))
        })
        .filter_map(|flow| flow["id"].as_str().map(str::to_string))
        .collect();

    let cited_by_open: Vec<&str> = list(document, "findings")
        .iter()
        .filter(|finding| is_open(finding))
        .flat_map(|finding| list(finding, "matrix"))
        .filter_map(Value::as_str)
        .collect();

    let flow_of: std::collections::HashMap<&str, &str> = list(document, "evidence")
        .iter()
        .filter_map(|item| Some((item["id"].as_str()?, item["flow"].as_str()?)))
        .collect();

    let mut rows = Vec::new();
    for row in list(document, "matrix") {
        let id = row["id"].as_str().unwrap_or_default();
        let status = row["status"].as_str().unwrap_or_default();
        let flows: std::collections::BTreeSet<&str> = list(row, "flows")
            .iter()
            .filter_map(Value::as_str)
            .chain(
                list(row, "evidence")
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|item| flow_of.get(item).copied()),
            )
            .collect();
        let repeated = OPEN_STATUSES.contains(&status)
            || cited_by_open.contains(&id)
            || flows.iter().any(|flow| driven.contains(*flow));
        if repeated {
            rows.push(id.to_string());
            driven.extend(flows.iter().map(|flow| flow.to_string()));
        }
    }

    let flows = list(document, "flows")
        .iter()
        .filter_map(|flow| flow["id"].as_str())
        .filter(|id| driven.contains(*id))
        .map(str::to_string)
        .collect();
    RerunPlan { rows, flows }
}

/// Python's `fnmatch.fnmatch` on POSIX, which is what `rerun.py` matches `touches` with:
/// `*` crosses `/`, so `src/**` and `src/*` both match `src/a/b.ts`.
pub fn fnmatch(pattern: &str, name: &str) -> bool {
    let mut regex = String::from("(?s)^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => regex.push_str(".*"),
            '?' => regex.push('.'),
            '[' => {
                // A class runs to the next `]`, a `]` straight after `[` or `[!` included.
                let mut j = i + 1;
                if j < chars.len() && chars[j] == '!' {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ']' {
                    j += 1;
                }
                while j < chars.len() && chars[j] != ']' {
                    j += 1;
                }
                if j >= chars.len() {
                    regex.push_str("\\[");
                } else {
                    let inner: String = chars[i + 1..j].iter().collect();
                    let (negated, inner) = match inner.strip_prefix('!') {
                        Some(rest) => (true, rest.to_string()),
                        None => (false, inner),
                    };
                    let inner = inner.replace('\\', "\\\\").replace('[', "\\[");
                    regex.push('[');
                    if negated {
                        regex.push('^');
                    }
                    regex.push_str(&inner);
                    regex.push(']');
                    i = j;
                }
            }
            other => regex.push_str(&regex::escape(&other.to_string())),
        }
        i += 1;
    }
    regex.push('$');
    Regex::new(&regex).is_ok_and(|compiled| compiled.is_match(name))
}

/// Every file the document names, as written: each item's `file` and `thumb`. The only
/// paths Review Desk will serve from a run's directory.
pub fn named_files(document: &Value) -> Vec<String> {
    list(document, "evidence")
        .iter()
        .flat_map(|item| [&item["file"], &item["thumb"]])
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Every evidence id the document holds.
pub fn evidence_ids(document: &Value) -> Vec<String> {
    list(document, "evidence")
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}
