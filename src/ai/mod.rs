pub mod localai;
pub mod memory;
pub mod persona;
pub mod recent;
pub mod sd;

use std::sync::LazyLock;
use tokio::sync::{Semaphore, SemaphorePermit};

/// Serializes chat calls to the Ollama host.
///
/// Ollama runs one model at a time on this GPU and overlapping generations
/// queue there anyway. A single permit keeps the waiting on our side, where the
/// request timeout applies.
///
/// Callers must not hold a permit across another `ollama_gate()` await, or the
/// second acquire deadlocks against the first.
static OLLAMA_GATE: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

pub async fn ollama_gate() -> SemaphorePermit<'static> {
    OLLAMA_GATE
        .acquire()
        .await
        .expect("OLLAMA_GATE is never closed")
}
