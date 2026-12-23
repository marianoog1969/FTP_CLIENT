//! Cliente que no deja cambiar nada en el servidor. Está por debajo de todo lo demás, así que ninguna
//! operación, ni una transferencia de otro día, puede saltárselo.

use std::path::Path;

use async_trait::async_trait;

use super::{Entry, Progress, RemoteClient, Stat};
use crate::error::{AppError, Result};

pub struct ReadOnly(pub Box<dyn RemoteClient>);

fn refuse<T>() -> Result<T> {
    Err(AppError::read_only())
}

#[async_trait]
impl RemoteClient for ReadOnly {
    async fn home(&mut self) -> Result<String> {
        self.0.home().await
    }

    async fn list(&mut self, path: &str) -> Result<(String, Vec<Entry>)> {
        self.0.list(path).await
    }

    async fn mkdir(&mut self, _path: &str) -> Result<()> {
        refuse()
    }

    async fn remove_file(&mut self, _path: &str) -> Result<()> {
        refuse()
    }

    async fn remove_dir(&mut self, _path: &str) -> Result<()> {
        refuse()
    }

    async fn rename(&mut self, _from: &str, _to: &str) -> Result<()> {
        refuse()
    }

    async fn chmod(&mut self, _path: &str, _mode: u32) -> Result<()> {
        refuse()
    }

    async fn stat(&mut self, path: &str) -> Result<Option<Stat>> {
        self.0.stat(path).await
    }

    async fn set_modified(&mut self, _path: &str, _modified: i64) -> Result<()> {
        refuse()
    }

    fn exact_times(&self) -> bool {
        self.0.exact_times()
    }

    fn hides_links(&self) -> bool {
        self.0.hides_links()
    }

    async fn read_tail(&mut self, path: &str, offset: u64) -> Result<Vec<u8>> {
        self.0.read_tail(path, offset).await
    }

    async fn download(&mut self, remote: &str, local: &Path, offset: u64, progress: Progress<'_>)
        -> Result<u64> {
        self.0.download(remote, local, offset, progress).await
    }

    async fn upload(&mut self, _local: &Path, _remote: &str, _offset: u64, _progress: Progress<'_>)
        -> Result<u64> {
        refuse()
    }

    async fn quit(&mut self) {
        self.0.quit().await
    }
}
