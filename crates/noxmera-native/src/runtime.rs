use std::{future::Future, sync::Arc};

#[derive(Clone)]
pub struct NetworkRuntime(Arc<tokio::runtime::Runtime>);

impl NetworkRuntime {
    pub fn new() -> std::io::Result<Self> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            // File IO (`tokio::fs`, `spawn_blocking`) runs on these threads. With a single one,
            // a long job such as a Forge installer or hashing a library queued every other
            // file write behind it, including parallel downloads. They start on demand and
            // exit after 10 s idle, so a launcher at rest keeps none of them.
            .max_blocking_threads(4)
            .thread_name("noxmera-network")
            .enable_all()
            .build()
            .map(Arc::new)
            .map(Self)
    }

    pub fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Request<T> {
        Request {
            handle: self.0.spawn(future),
        }
    }
}

/// Dropping a view/task also cancels its HTTP request, including thumbnail batches.
pub struct Request<T> {
    pub handle: tokio::task::JoinHandle<T>,
}

impl<T> Drop for Request<T> {
    fn drop(&mut self) {
        self.handle.abort();
    }
}
