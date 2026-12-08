use std::cell::Cell;
use std::future::Future;
use std::time::Duration;

#[derive(Clone, Copy, Default)]
pub struct Diagnostics {
    pub queries: u64,
    pub pool_wait: Duration,
    pub deliveries: u64,
    pub begin_duration: Duration,
}

tokio::task_local! {
    static CURRENT: Cell<Diagnostics>;
}

pub fn record(update: impl FnOnce(&mut Diagnostics)) {
    let _ = CURRENT.try_with(|diagnostics| {
        let mut current = diagnostics.get();
        update(&mut current);
        diagnostics.set(current);
    });
}

pub async fn measure<T>(future: impl Future<Output = T>) -> (T, Diagnostics) {
    CURRENT
        .scope(Cell::new(Diagnostics::default()), async {
            let output = future.await;
            (output, CURRENT.with(Cell::get))
        })
        .await
}
