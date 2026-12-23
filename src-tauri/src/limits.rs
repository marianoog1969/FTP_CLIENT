//! Límite de velocidad común a todas las conexiones, uno por sentido.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};

use tokio::time::Instant;

/// Reparte los bytes por segundo permitidos entre quienes los piden, por orden de llegada.
#[derive(Default)]
pub struct Limiter {
    /// Cero es sin límite.
    rate: AtomicU64,
    /// Momento a partir del que se puede volver a mover algo.
    free: Mutex<Option<Instant>>,
}

impl Limiter {
    pub fn set(&self, bytes_per_second: u64) {
        self.rate.store(bytes_per_second, Ordering::Relaxed);
        *self.free.lock().unwrap() = None;
    }

    /// Bytes que conviene mover de una vez: con un límite bajo, trozos pequeños para no ir a tirones.
    pub fn chunk(&self, max: usize) -> usize {
        match self.rate.load(Ordering::Relaxed) {
            0 => max,
            rate => ((rate / 10) as usize).clamp(1024.min(max), max),
        }
    }

    /// Espera lo necesario para que `bytes` más no superen el límite.
    pub async fn take(&self, bytes: usize) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let until = {
            let mut free = self.free.lock().unwrap();
            let now = Instant::now();
            let start = free.map_or(now, |f| f.max(now));
            *free = Some(start + Duration::from_secs_f64(bytes as f64 / rate as f64));
            start
        };
        tokio::time::sleep_until(until).await;
    }
}

#[derive(Default)]
pub struct Limits {
    pub upload: Limiter,
    pub download: Limiter,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shares_the_limit() {
        let limiter = Limiter::default();
        limiter.set(1_000_000);
        let start = Instant::now();
        let one = async {
            for _ in 0..5 {
                limiter.take(limiter.chunk(256 << 10)).await;
            }
        };
        let two = async {
            for _ in 0..5 {
                limiter.take(limiter.chunk(256 << 10)).await;
            }
        };
        tokio::join!(one, two);
        let seconds = start.elapsed().as_secs_f64();
        assert!((0.85..1.3).contains(&seconds), "{seconds}");
    }
}
