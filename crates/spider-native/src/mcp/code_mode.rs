use crate::db::{Database, Result};
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Runtime, Value as JsValue};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant},
};

const API_VERSION: &str = "spidey.code.v1";
const MAX_SOURCE_BYTES: usize = 16 * 1024;
const MAX_CALLS: usize = 16;
const MAX_HOST_BYTES: usize = 1024 * 1024;
const MAX_RESULT_BYTES: usize = 128 * 1024;
const EXECUTION_TIME: Duration = Duration::from_secs(2);
const METHODS: [(&str, &str, &str); 4] = [
    (
        "status",
        "spidey_get_status",
        "Latest and previous crawl with progress and issue counts.",
    ),
    (
        "urls",
        "spidey_list_urls",
        "Rows and nextCursor. Search matches URLs, titles and descriptions.",
    ),
    (
        "issues",
        "spidey_get_issues",
        "Groups of SEO findings with rule IDs, priority and count.",
    ),
    (
        "inspect",
        "spidey_inspect_url",
        "Extracted URL metadata, links and SEO evidence.",
    ),
];
const EXAMPLE: &str = r#"const { crawl } = spidey.status();
if (!crawl) return { crawl: null };
const { groups } = spidey.issues({ crawlId: crawl.crawlId });
return { seed: crawl.seedUrl, issues: groups.slice(0, 5) };"#;

const MAKE_API: &str = r#"((host, methods) => {
    const parse = JSON.parse;
    const stringify = JSON.stringify;
    const api = Object.create(null);
    for (const method of methods) {
        api[method] = (args = {}) => parse(host(method, stringify(args)));
    }
    return Object.freeze(api);
})"#;

pub(super) fn tools() -> [Value; 2] {
    let tool = |name, description, properties: Value, required: &[&str], output: Value| {
        json!({
            "name": name, "description": description,
            "inputSchema": {"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "outputSchema": {"type":"object","properties":output,"required":output.as_object().unwrap().keys().collect::<Vec<_>>(),"additionalProperties":false},
            "annotations": {"readOnlyHint":true,"openWorldHint":false}
        })
    };
    let version = json!({"type":"string","const":API_VERSION});
    [
        tool(
            "search",
            "Discover Spidey's read-only JavaScript methods, argument schemas and API version. Omit query to list every method.",
            json!({"query":{"type":"string","maxLength":256}}),
            &[],
            json!({"apiVersion":version,"methods":{"type":"array","items":{"type":"object"}},"example":{"type":"string"}}),
        ),
        tool(
            "execute",
            "Run a synchronous JavaScript function body with a read-only spidey object. Use return to send back a JSON value. Call search for method schemas and the API version.",
            json!({"apiVersion":version,"code":{"type":"string","minLength":1,"maxLength":MAX_SOURCE_BYTES}}),
            &["apiVersion", "code"],
            json!({"apiVersion":version,"result":{}}),
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    #[serde(default)]
    query: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Execute {
    api_version: String,
    code: String,
}

pub(super) fn call(path: &Path, name: &str, params: Option<&Value>) -> Result<Value> {
    let args = || params.cloned().unwrap_or_else(|| json!({}));
    match name {
        "search" => {
            let Search { query } =
                serde_json::from_value(args()).map_err(|_| "Expected an optional query string")?;
            if query.chars().count() > 256 {
                return Err("Search query exceeds 256 characters".into());
            }
            Ok(search(&query))
        }
        "execute" => {
            let Execute { api_version, code } = serde_json::from_value(args())
                .map_err(|_| "Expected apiVersion and code strings")?;
            if api_version != API_VERSION {
                return Err(format!("Unsupported API version. Use {API_VERSION}"));
            }
            if code.trim().is_empty() || code.len() > MAX_SOURCE_BYTES {
                return Err("Code must be nonempty and at most 16 KiB".into());
            }
            execute(path, &code).map(|result| json!({"apiVersion":API_VERSION,"result":result}))
        }
        _ => Err("Unknown Code Mode tool".into()),
    }
}

fn search(query: &str) -> Value {
    let query = query.to_lowercase();
    let definitions = super::tools();
    let methods: Vec<_> = METHODS
        .iter()
        .filter_map(|&(method, tool, returns)| {
            let definition = definitions.iter().find(|definition| definition["name"] == tool).unwrap();
            let function = format!("spidey.{method}");
            let description = definition["description"].as_str().unwrap();
            let searchable = format!("{function} {description} {returns}").to_lowercase();
            query.split_whitespace().all(|word| searchable.contains(word)).then(|| {
                json!({"name":function,"description":description,"arguments":definition["inputSchema"],"returns":returns})
            })
        })
        .collect();
    json!({"apiVersion":API_VERSION,"methods":methods,"example":EXAMPLE})
}

fn execute(path: &Path, code: &str) -> Result<Value> {
    let deadline = Instant::now() + EXECUTION_TIME;
    let db = Database::open_reader(path)?;
    db.conn
        .busy_timeout(Duration::from_millis(250))
        .map_err(|error| error.to_string())?;
    db.conn
        .progress_handler(1_000, Some(move || Instant::now() >= deadline));
    db.batch("BEGIN")?;

    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(16 * 1024 * 1024);
    runtime.set_max_stack_size(256 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let calls = Cell::new(0);
    let bytes = Cell::new(0);
    context.with(|ctx| {
        // The bridge is captured by the API methods. It is never registered globally.
        let host = Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, method: String, args: String| {
                let response = (|| {
                    if calls.get() >= MAX_CALLS {
                        return Err(
                            "Code Mode allows at most 16 Spidey method calls per execution".into(),
                        );
                    }
                    calls.set(calls.get() + 1);
                    if Instant::now() >= deadline {
                        return Err("Code Mode execution timed out".into());
                    }
                    let (_, tool, _) = METHODS
                        .iter()
                        .find(|(name, _, _)| *name == method)
                        .ok_or("Unknown Spidey method")?;
                    if args.len() > MAX_SOURCE_BYTES {
                        return Err("Spidey method arguments exceed 16 KiB".into());
                    }
                    let args =
                        serde_json::from_str(&args).map_err(|_| "Expected JSON arguments")?;
                    let result = super::read(&db, tool, &args)?.to_string();
                    if bytes.get() + result.len() > MAX_HOST_BYTES {
                        // Stop serving reads once the cumulative result budget is exhausted.
                        bytes.set(MAX_HOST_BYTES);
                        return Err(
                            "Spidey method results exceed the 1 MiB execution budget".into()
                        );
                    }
                    bytes.set(bytes.get() + result.len());
                    Ok(result)
                })();
                response.map_err(|message: String| Exception::throw_message(&ctx, &message))
            },
        )
        .map_err(|error| error.to_string())?;

        let run = || -> rquickjs::Result<_> {
            let make_api: Function = ctx.eval(MAKE_API)?;
            let methods = METHODS.map(|(method, _, _)| method);
            let methods = ctx.json_parse(json!(methods).to_string())?;
            let api: JsValue = make_api.call((host, methods))?;
            let construct: rquickjs::Constructor = ctx.globals().get("Function")?;
            let program: Function =
                construct.construct(("spidey", format!("\"use strict\";\n{code}\n")))?;
            let result: JsValue = program.call((api,))?;
            if result.is_undefined() || result.is_promise() {
                return Err(Exception::throw_message(
                    &ctx,
                    "Return a synchronous JSON value from the script",
                ));
            }
            let output = ctx.json_stringify(result)?.ok_or_else(|| {
                Exception::throw_message(&ctx, "Return a JSON value from the script")
            })?;
            output.to_string()
        };
        let output = run().catch(&ctx).map_err(|error| {
            if Instant::now() >= deadline {
                "Code Mode execution timed out".to_string()
            } else {
                error.to_string().chars().take(512).collect()
            }
        })?;
        if output.len() > MAX_RESULT_BYTES {
            return Err("Code Mode result exceeds 128 KiB. Return fewer fields or rows".into());
        }
        serde_json::from_str(&output).map_err(|_| "Code Mode result could not be decoded".into())
    })
}
