//! Pure-functional Typst extension evaluator with worker isolation, bounded
//! concurrency, timeouts, panic containment, and JSON ↔ `typst::foundations::Value`
//! marshaling.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use serde_json::Value as JsonValue;
use thiserror::Error;
use typst::comemo::Track;
use typst::engine::{Engine, Route, Sink, Traced};
use typst::foundations::{Args, Context, Func, Module, Value};
use typst::introspection::EmptyIntrospector;
use typst::syntax::Span;
use typst::utils::Protected;
use typst::{World, WorldExt};

use super::world::{compute_peers_fingerprint, ExtensionSource, ExtensionWorld, PeerExtension};

/// Maximum serialized JSON payload an extension call may return (4 MiB).
const MAX_RETURN_JSON_BYTES: usize = 4 * 1024 * 1024;

/// Zero-allocation byte counter that aborts serialization immediately once
/// `limit` bytes are exceeded.
struct BoundedCounter {
    written: usize,
    limit: usize,
}

impl io::Write for BoundedCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.written = self.written.saturating_add(buf.len());
        if self.written > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "return payload exceeds byte cap",
            ));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Maximum concurrent extension worker threads (prevents thread exhaustion if
/// a misbehaving extension repeatedly times out before being quarantined).
const MAX_CONCURRENT_WORKERS: usize = 16;

static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

struct WorkerSlotGuard;

impl WorkerSlotGuard {
    fn try_acquire() -> Option<Self> {
        let mut current = ACTIVE_WORKERS.load(Ordering::Acquire);
        loop {
            if current >= MAX_CONCURRENT_WORKERS {
                return None;
            }
            match ACTIVE_WORKERS.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for WorkerSlotGuard {
    fn drop(&mut self) {
        ACTIVE_WORKERS.fetch_sub(1, Ordering::Release);
    }
}

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("failed to initialize extension world: {0}")]
    World(String),
    #[error("Typst evaluation error: {0}")]
    Eval(String),
    #[error("exported function `{0}` not found in extension entry")]
    MissingHandler(String),
    #[error("exported binding `{0}` is not a function")]
    NotAFunction(String),
    #[error("argument conversion failed: {0}")]
    Args(String),
    #[error("return value serialization failed: {0}")]
    Serialize(String),
    #[error("extension timed out after {0}ms")]
    Timeout(u64),
    #[error("extension runtime is busy (too many concurrent evaluations)")]
    Busy,
    #[error("extension panicked during evaluation")]
    Panicked,
}

/// Evaluate an extension's entry module and invoke `handler(args...)` on an
/// isolated thread with a wall-clock timeout and bounded concurrency.
///
/// Running on a dedicated thread guarantees:
/// - Tauri's main/IPC thread and `PreviewPipeline`'s compile worker are never
///   blocked.
/// - Panics are contained via `catch_unwind`.
/// - A runaway loop times out cleanly so the caller can quarantine the
///   extension without spawning unbounded worker threads.
#[cfg(test)]
pub fn invoke_typst_function(
    source: ExtensionSource,
    entry: String,
    handler: String,
    args_json: Vec<JsonValue>,
    timeout_ms: u64,
) -> Result<JsonValue, RuntimeError> {
    invoke_typst_function_with_peers(source, entry, handler, args_json, Vec::new(), timeout_ms)
}

pub fn invoke_typst_function_with_peers(
    source: ExtensionSource,
    entry: String,
    handler: String,
    args_json: Vec<JsonValue>,
    peers: Vec<PeerExtension>,
    timeout_ms: u64,
) -> Result<JsonValue, RuntimeError> {
    let slot = WorkerSlotGuard::try_acquire().ok_or(RuntimeError::Busy)?;
    let (tx, rx) = mpsc::channel();

    let spawn_res = thread::Builder::new()
        .name(format!("ext-eval-{handler}"))
        .spawn(move || {
            // Keep the slot occupied until the worker thread actually exits,
            // even if the caller already timed out.
            let _slot = slot;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                invoke_sync(source, &entry, &handler, args_json, peers)
            }));
            let outcome = match result {
                Ok(res) => res,
                Err(_) => Err(RuntimeError::Panicked),
            };
            let _ = tx.send(outcome);
        });

    if let Err(e) = spawn_res {
        return Err(RuntimeError::World(format!(
            "failed to spawn extension worker: {e}"
        )));
    }

    match rx.recv_timeout(Duration::from_millis(timeout_ms)) {
        Ok(res) => res,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(RuntimeError::Timeout(timeout_ms)),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(RuntimeError::Panicked),
    }
}

/// Warm an extension's evaluated Typst module cache on a background thread so
/// the first passive `on_paste` invocation doesn't pay cold-start eval cost.
pub fn prewarm_module(source: ExtensionSource, entry: String, peers: Vec<PeerExtension>) {
    let _ = thread::Builder::new()
        .name("ext-prewarm".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = load_or_eval_module(source, &entry, peers);
            }));
        });
}

fn load_or_eval_module(
    source: ExtensionSource,
    entry: &str,
    peers: Vec<PeerExtension>,
) -> Result<(Arc<ExtensionWorld>, Module), RuntimeError> {
    let peers_fp = compute_peers_fingerprint(&peers);
    match &source {
        ExtensionSource::Memory(bundle) => {
            if let Some(cached) = bundle.cached_module(entry, peers_fp) {
                return Ok(cached);
            }
        }
        ExtensionSource::Directory(bundle) => {
            if let Some(cached) = bundle.cached_module(entry, peers_fp) {
                return Ok(cached);
            }
        }
    }

    let mem_ref = match &source {
        ExtensionSource::Memory(b) => Some(Arc::clone(b)),
        ExtensionSource::Directory(_) => None,
    };
    let dir_ref = match &source {
        ExtensionSource::Directory(b) => Some(Arc::clone(b)),
        ExtensionSource::Memory(_) => None,
    };

    let world = Arc::new(
        ExtensionWorld::new_with_peers(source, entry, peers).map_err(RuntimeError::World)?,
    );
    let main_src = world
        .main_source()
        .map_err(|e| RuntimeError::World(format!("cannot read entry {entry:?}: {e}")))?;

    let mut sink = Sink::new();
    let traced = Traced::default();
    let route = Route::default();

    let module = typst_eval::eval(
        (world.as_ref() as &dyn World).track(),
        world.library(),
        traced.track(),
        sink.track_mut(),
        route.track(),
        &main_src,
    )
    .map_err(|diags| RuntimeError::Eval(format_diagnostics(&world, &diags)))?;

    let stamps = world.read_stamps();
    if let Some(bundle) = mem_ref {
        bundle.store_module(
            entry.to_string(),
            peers_fp,
            Arc::clone(&world),
            module.clone(),
            stamps,
        );
    } else if let Some(bundle) = dir_ref {
        bundle.store_module(
            entry.to_string(),
            peers_fp,
            Arc::clone(&world),
            module.clone(),
            stamps,
        );
    }

    Ok((world, module))
}

fn invoke_sync(
    source: ExtensionSource,
    entry: &str,
    handler: &str,
    args_json: Vec<JsonValue>,
    peers: Vec<PeerExtension>,
) -> Result<JsonValue, RuntimeError> {
    let (world, module) = load_or_eval_module(source, entry, peers)?;

    let binding = module
        .scope()
        .get(handler)
        .ok_or_else(|| RuntimeError::MissingHandler(handler.to_string()))?;

    let func: Func = match binding.read() {
        Value::Func(f) => f.clone(),
        _ => return Err(RuntimeError::NotAFunction(handler.to_string())),
    };

    let mut typst_args = Args::new(Span::detached(), std::iter::empty::<Value>());
    for arg in args_json {
        let val: Value =
            serde_json::from_value(arg).map_err(|e| RuntimeError::Args(e.to_string()))?;
        typst_args.push(Span::detached(), val);
    }

    let traced = Traced::default();
    let introspector = EmptyIntrospector;
    let mut call_sink = Sink::new();
    let mut engine = Engine {
        world: (world.as_ref() as &dyn World).track(),
        library: world.library(),
        introspector: Protected::new(introspector.track()),
        traced: traced.track(),
        sink: call_sink.track_mut(),
        route: Route::default(),
    };
    let context = Context::none();

    let returned = func
        .call(&mut engine, context.track(), typst_args)
        .map_err(|diags| RuntimeError::Eval(format_diagnostics(&world, &diags)))?;

    let json_val =
        serde_json::to_value(&returned).map_err(|e| RuntimeError::Serialize(e.to_string()))?;

    let mut counter = BoundedCounter {
        written: 0,
        limit: MAX_RETURN_JSON_BYTES,
    };
    if let Err(err) = serde_json::to_writer(&mut counter, &json_val) {
        if counter.written > MAX_RETURN_JSON_BYTES {
            return Err(RuntimeError::Serialize(format!(
                "return payload exceeds {MAX_RETURN_JSON_BYTES}-byte cap"
            )));
        }
        return Err(RuntimeError::Serialize(err.to_string()));
    }

    Ok(json_val)
}

fn format_diagnostics(
    world: &ExtensionWorld,
    diags: &[typst::diag::SourceDiagnostic],
) -> String {
    diags
        .iter()
        .map(|d| {
            let loc = d
                .span
                .id()
                .and_then(|id| {
                    let src = world.source(id).ok()?;
                    let range = world.range(d.span)?;
                    let (line, col) = src.lines().byte_to_line_column(range.start)?;
                    Some(format!(
                        "{}:{}:{}",
                        id.vpath().get_without_slash(),
                        line + 1,
                        col + 1
                    ))
                })
                .unwrap_or_else(|| "extension".to_string());
            format!("{loc}: {}", d.message)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::invoke_typst_function;
    use crate::extensions::world::ExtensionSource;
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn evaluates_pure_typst_function_with_json_roundtrip_and_caches_module() {
        let mut files = HashMap::new();
        files.insert(
            "main.typ".to_string(),
            r#"
            #let on_convert(ctx) = {
              let out = ctx.selection.text.replace("\\alpha", "alpha")
              (
                edits: ((from: ctx.selection.from, to: ctx.selection.to, insert: out),),
                toast: (level: "success", message: "Converted"),
              )
            }
            "#
            .to_string(),
        );

        let source = ExtensionSource::from_strings(files);
        for text in ["\\alpha", "\\alpha + 1"] {
            let res = invoke_typst_function(
                source.clone(),
                "main.typ".into(),
                "on_convert".into(),
                vec![json!({
                    "selection": { "from": 0, "to": text.len(), "text": text }
                })],
                1_000,
            )
            .expect("typst function should succeed");

            assert_eq!(res["edits"][0]["insert"], text.replace("\\alpha", "alpha"));
            assert_eq!(res["toast"]["level"], "success");
        }
    }
}
