//! Authenticate staged and installed chunks independently. Reuse only bytes at
//! their signed offsets. Never patch an archive that an open map might be using.

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
};

use super::super::{ArtifactRecord, archive, chunks::BYTES, digest, hash_file_sha256};
use super::{PublishError, io, reject, staging};

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Staged,
    Installed,
    Publisher,
}

struct Block {
    span: Range<u64>,
    hash: String,
    origin: Origin,
}

impl Block {
    fn verify(&self, art: &ArtifactRecord, bytes: &[u8]) -> Result<(), PublishError> {
        if digest(bytes) != self.hash {
            return Err(reject(format!(
                "chunk mismatch for {} at {}",
                art.path, self.span.start
            )));
        }
        Ok(())
    }

    // A single publisher request can cover the remaining contiguous run.
    fn run(&self, pending: &[Self], allowance: u64) -> usize {
        pending
            .iter()
            .take_while(|b| {
                b.origin == self.origin
                    && (self.origin != Origin::Publisher
                        || b.span.end - self.span.start <= allowance)
            })
            .count()
    }
}

pub(super) struct Ranges {
    partial: PathBuf,
    base: PathBuf,
    blocks: Vec<Block>,
    pub transfer: u64,
    pub additional: u64,
}

fn existing_blocking(path: &Path) -> Result<Option<File>, PublishError> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => File::open(path).map(Some).map_err(|e| io(path, e)),
        Ok(_) => Err(reject(format!(
            "expected regular file at {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(path, e)),
    }
}

struct Candidate {
    path: PathBuf,
    file: Option<File>,
    len: u64,
}

impl Candidate {
    fn open_blocking(path: PathBuf) -> Result<Self, PublishError> {
        let file = existing_blocking(&path)?;
        let len = file
            .as_ref()
            .map(File::metadata)
            .transpose()
            .map_err(|e| io(&path, e))?
            .map_or(0, |m| m.len());
        Ok(Self { path, file, len })
    }

    fn matches_blocking(
        &mut self,
        span: &Range<u64>,
        hash: &str,
        buf: &mut [u8],
    ) -> Result<bool, PublishError> {
        let Some(file) = &mut self.file else {
            return Ok(false);
        };
        if span.end > self.len {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(span.start))
            .and_then(|_| file.read_exact(buf))
            .map_err(|e| io(&self.path, e))?;
        Ok(digest(buf) == hash)
    }
}

impl Ranges {
    pub(super) fn inspect_blocking(
        dir: &Path,
        art: &ArtifactRecord,
        hashes: &[String],
        previous: Option<&ArtifactRecord>,
    ) -> Result<Self, PublishError> {
        let mut staged = Candidate::open_blocking(dir.join(format!("{}.part", art.path)))?;
        let mut base = Candidate::open_blocking(dir.join(&art.path))?;
        if base.file.is_none()
            && let Some(old) = previous
        {
            staging::validate_destination_blocking(dir, &old.path)?;
            base = Candidate::open_blocking(dir.join(&old.path))?;
        }
        let mut blocks = Vec::with_capacity(hashes.len());
        let mut transfer = 0;
        let mut buf = vec![0; BYTES as usize];
        for (i, hash) in hashes.iter().enumerate() {
            let start = i as u64 * BYTES;
            let end = (start + BYTES).min(art.size_bytes);
            let span = start..end;
            buf.truncate((end - start) as usize);
            let origin = if staged.matches_blocking(&span, hash, &mut buf)? {
                Origin::Staged
            } else if base.matches_blocking(&span, hash, &mut buf)? {
                Origin::Installed
            } else {
                transfer += end - start;
                Origin::Publisher
            };
            blocks.push(Block {
                span,
                hash: hash.clone(),
                origin,
            });
        }
        // Non-Unix platforms rebuild private staging before writing to an existing path.
        let additional = if cfg!(unix) {
            art.size_bytes.saturating_sub(staged.len)
        } else {
            art.size_bytes
        };
        Ok(Self {
            partial: staged.path,
            base: base.path,
            blocks,
            transfer,
            additional,
        })
    }

    fn first_missing_size(&self) -> Option<u64> {
        self.blocks
            .iter()
            .find(|block| block.origin == Origin::Publisher)
            .map(|block| block.span.end - block.span.start)
    }

    pub(super) fn fetch_blocking(
        &self,
        dir: &Path,
        art: &ArtifactRecord,
        url: &str,
        transfer: &mut super::mirror::Transfer<'_>,
    ) -> Result<Option<u64>, PublishError> {
        if let Some(next) = self
            .first_missing_size()
            .filter(|&size| size > transfer.remaining)
        {
            return Ok(Some(next));
        }
        let mut output = writable_blocking(&self.partial, art.size_bytes)?;
        let mut pending = self.blocks.as_slice();
        let mut buf = vec![0; BYTES as usize];
        while let Some((first, rest)) = pending.split_first() {
            transfer.check()?;
            if first.origin == Origin::Staged {
                pending = rest;
                continue;
            }
            let remote = first.origin == Origin::Publisher;
            let start = first.span.start;
            if remote
                && let Some(bytes) =
                    transfer.try_blocking(art, start, first.span.end - start, &first.hash)
            {
                output
                    .seek(SeekFrom::Start(start))
                    .and_then(|_| output.write_all(&bytes))
                    .map_err(|e| io(&self.partial, e))?;
                pending = rest;
                continue;
            }
            transfer.check()?;
            let run = first.run(pending, transfer.remaining);
            if run == 0 {
                return Ok(Some(first.span.end - start));
            }
            let (batch, rest) = pending.split_at(run);
            let end = batch
                .last()
                .ok_or_else(|| reject("empty archive range"))?
                .span
                .end;
            let mut input = if remote {
                transfer.count_publisher_request();
                open_blocking(url, start..end, art.size_bytes)?
            } else {
                local_blocking(&self.base, start)?
            };
            output
                .seek(SeekFrom::Start(start))
                .map_err(|e| io(&self.partial, e))?;
            for block in batch {
                transfer.check()?;
                let len = block.span.end - block.span.start;
                buf.truncate(len as usize);
                input
                    .read_exact(&mut buf)
                    .map_err(|e| io(Path::new(&art.path), e))?;
                block.verify(art, &buf)?;
                output.write_all(&buf).map_err(|e| io(&self.partial, e))?;
                if remote {
                    transfer.remaining -= len;
                }
            }
            pending = rest;
        }
        output
            .set_len(art.size_bytes)
            .map_err(|e| io(&self.partial, e))?;
        drop(output);
        self.commit_blocking(dir, art)?;
        Ok(None)
    }

    fn commit_blocking(&self, dir: &Path, art: &ArtifactRecord) -> Result<(), PublishError> {
        let (size, hash) = hash_file_sha256(&self.partial)?;
        if size != art.size_bytes || hash != art.sha256_hex {
            return Err(reject(format!("archive digest mismatch for {}", art.path)));
        }
        let mut reader = File::open(&self.partial).map_err(|e| io(&self.partial, e))?;
        archive::check_reader_blocking(&mut reader, &self.partial, art)?;
        drop(reader);
        let dest = dir.join(&art.path);
        fs::rename(&self.partial, &dest).map_err(|e| io(&dest, e))
    }
}

#[cfg(unix)]
fn writable_blocking(path: &Path, _size: u64) -> Result<File, PublishError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Some(original) = existing_blocking(path)? else {
        return File::options()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(path)
            .map_err(|e| io(path, e));
    };
    let expected = original.metadata().map_err(|e| io(path, e))?;
    let file = File::options()
        .write(true)
        .open(path)
        .map_err(|e| io(path, e))?;
    let actual = file.metadata().map_err(|e| io(path, e))?;
    let current = path.symlink_metadata().map_err(|e| io(path, e))?;
    let identity = |m: &fs::Metadata| (m.dev(), m.ino());
    if actual.nlink() != 1
        || identity(&actual) != identity(&current)
        || identity(&actual) != identity(&expected)
    {
        return Err(reject(format!(
            "refusing linked staging file {}",
            path.display()
        )));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn writable_blocking(path: &Path, size: u64) -> Result<File, PublishError> {
    let dir = path
        .parent()
        .ok_or_else(|| reject("missing staging directory"))?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| io(dir, e))?;
    if let Some(old) = existing_blocking(path)? {
        std::io::copy(&mut old.take(size), &mut file).map_err(|e| io(path, e))?;
    }
    file.persist(path).map_err(|e| io(path, e.error))
}

fn local_blocking(path: &Path, start: u64) -> Result<Box<dyn Read>, PublishError> {
    let mut file = File::open(path).map_err(|e| io(path, e))?;
    file.seek(SeekFrom::Start(start)).map_err(|e| io(path, e))?;
    Ok(Box::new(file))
}

fn open_blocking(url: &str, span: Range<u64>, total: u64) -> Result<Box<dyn Read>, PublishError> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        let path = Path::new(url.strip_prefix("file://").unwrap_or(url));
        if fs::metadata(path).map_err(|e| io(path, e))?.len() != total {
            return Err(reject(format!("wrong publisher size for {url}")));
        }
        return local_blocking(path, span.start);
    }
    let full = span == (0..total);
    let range = format!("{}-{}", span.start, span.end - 1);
    let mut request = ureq::get(url).set("Accept-Encoding", "identity");
    if !full {
        request = request.set("Range", &format!("bytes={range}"));
    }
    let resp = request.call().map_err(|err| PublishError::R2 {
        url: url.to_owned(),
        reason: err.to_string(),
    })?;
    let status = if full {
        resp.status() == 200
    } else {
        resp.status() == 206
            && resp.header("Content-Range") == Some(format!("bytes {range}/{total}").as_str())
    };
    if !status
        || resp
            .header("Content-Encoding")
            .is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        || resp
            .header("Content-Length")
            .is_some_and(|s| s.parse::<u64>().ok() != Some(span.end - span.start))
    {
        return Err(reject(format!(
            "invalid archive response for {url} at {range}"
        )));
    }
    Ok(resp.into_reader())
}
