//! A loaded plugin and one call into it, with CPU budget, memory cap and wall-clock timeout. `Plugin::call`: fresh
//! instance each time, so only `kv` persists, dropped when the task is cancelled; `call_tidying`: a cancelled call
//! gets a short time of its own to clean up; `Call`: task and actor context; `ended`: why a call stopped early;
//! `Stdio`, `Lines`: plugin output into the log.

use std::fmt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use rmlx_plugin_api::host::log::Level;
use rmlx_plugin_api::host::types::{Error, ErrorKind};
use rmlx_plugin_api::manifest::Manifest;
use rmlx_types::{Actor, TaskCtx};
use tokio::io::AsyncWrite;
use wasmtime::component::InstancePre;
use wasmtime::{Engine, Store, Trap, UpdateDeadline};
use wasmtime_wasi::WasiCtx;
use wasmtime_wasi::cli::{IsTerminal, StdoutStream};

use super::engine::TICK;
use super::limits::OverMemory;
use crate::host::{Shared, State, cancelled, error, failed};

pub struct Plugin {
    engine: Engine,
    pre: InstancePre<State>,
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
pub struct Call {
    pub task: Option<TaskCtx>,
    pub timeout: Option<Duration>,
    pub actor: Option<Actor>,
}

impl Plugin {
    pub(super) fn new(engine: Engine, pre: InstancePre<State>, shared: Arc<Shared>) -> Self {
        Self { engine, pre, shared }
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.shared.manifest
    }

    #[must_use]
    pub(crate) fn ai(&self) -> bool {
        self.shared.grants.ai()
    }

    pub async fn call<R, F, Fut>(&self, call: Call, f: F) -> Result<R, Error>
    where
        F: FnOnce(Store<State>, InstancePre<State>) -> Fut,
        Fut: Future<Output = wasmtime::Result<R>>,
    {
        let cancel = call.task.as_ref().map(|ctx| ctx.cancel.clone());
        let run = self.run(call, f);
        match cancel {
            Some(cancel) => cancel.run_until_cancelled(run).await.unwrap_or_else(|| Err(cancelled())),
            None => run.await,
        }
    }

    pub(crate) async fn call_tidying<R, F, Fut>(self: Arc<Self>, call: Call, f: F) -> Result<R, Error>
    where
        R: Send + 'static,
        F: FnOnce(Store<State>, InstancePre<State>) -> Fut + Send + 'static,
        Fut: Future<Output = wasmtime::Result<R>> + Send + 'static,
    {
        let Some(cancel) = call.task.as_ref().map(|ctx| ctx.cancel.clone()) else { return self.run(call, f).await };
        let (told, cleanup) = (cancel.clone(), self.shared.limits.cleanup);
        let run = tokio::spawn(async move {
            let late = async {
                told.cancelled().await;
                tokio::time::sleep(cleanup).await;
            };
            tokio::select! {
                out = self.run(call, f) => out,
                () = late => Err(cancelled()),
            }
        });
        match cancel.run_until_cancelled(run).await {
            Some(ran) => ran.unwrap_or_else(|e| Err(failed(e.to_string()))),
            None => Err(cancelled()),
        }
    }

    async fn run<R, F, Fut>(&self, call: Call, f: F) -> Result<R, Error>
    where
        F: FnOnce(Store<State>, InstancePre<State>) -> Fut,
        Fut: Future<Output = wasmtime::Result<R>>,
    {
        let limits = self.shared.limits;
        let (calls, quick) = (&self.shared.calls, &self.shared.quick);
        let slot = match call.task {
            Some(_) => calls.acquire().await,
            None => tokio::select! {
                slot = calls.acquire() => slot,
                slot = quick.acquire() => slot,
            },
        };
        let _slot = slot.map_err(|e| failed(e.to_string()))?;
        let timeout = call.timeout.unwrap_or(limits.wall);
        let stdio = Stdio(self.shared.clone());
        let wasi = WasiCtx::builder().stdout(stdio.clone()).stderr(stdio).build();
        let mut store = Store::new(&self.engine, State::new(self.shared.clone(), call.task, call.actor, wasi));
        store.limiter(|state| &mut state.memory);
        let budget = limits.cpu.as_millis().div_ceil(TICK.as_millis());
        let mut used = 0;
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |_| {
            used += 1;
            Ok(if used > budget { UpdateDeadline::Interrupt } else { UpdateDeadline::Yield(1) })
        });
        match tokio::time::timeout(timeout, f(store, self.pre.clone())).await {
            Ok(Ok(out)) => Ok(out),
            Ok(Err(e)) => Err(ended(&e, &self.shared)),
            Err(_) => Err(error(ErrorKind::Timeout, "plugin_failed", format!("the call took over {timeout:?}"))),
        }
    }
}

fn ended(e: &wasmtime::Error, shared: &Shared) -> Error {
    let limits = shared.limits;
    let out = if let Some(own) = e.downcast_ref::<Error>() {
        own.clone()
    } else if e.is::<OverMemory>() {
        error(ErrorKind::TooLarge, "plugin_failed", format!("over its memory limit of {} bytes", limits.memory))
    } else if let Some(Trap::Interrupt) = e.downcast_ref::<Trap>() {
        error(ErrorKind::Timeout, "plugin_failed", format!("over its CPU budget of {:?}", limits.cpu))
    } else {
        failed(format!("{e:#}"))
    };
    shared.log.write(Level::Error, &out.detail);
    out
}

impl fmt::Debug for Plugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plugin").field("name", &self.shared.manifest.name).finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct Stdio(Arc<Shared>);

impl IsTerminal for Stdio {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl StdoutStream for Stdio {
    fn async_stream(&self) -> Box<dyn AsyncWrite + Send + Sync> {
        Box::new(Lines { shared: self.0.clone(), line: Vec::new() })
    }
}

const LINE: usize = 4096;

struct Lines {
    shared: Arc<Shared>,
    line: Vec<u8>,
}

impl Lines {
    fn flush_line(&mut self) {
        if !self.line.is_empty() {
            self.shared.log.write(Level::Info, String::from_utf8_lossy(&self.line).trim_end());
            self.line.clear();
        }
    }
}

impl AsyncWrite for Lines {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        for &byte in buf {
            if byte == b'\n' || this.line.len() == LINE {
                this.flush_line();
            }
            if byte != b'\n' {
                this.line.push(byte);
            }
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.get_mut().flush_line();
        Poll::Ready(Ok(()))
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.flush_line();
    }
}
