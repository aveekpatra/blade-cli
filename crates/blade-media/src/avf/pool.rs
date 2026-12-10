//! Open files and their frame decoders, kept between requests.
//!
//! Opening a file, loading its tracks and starting a hardware decoder costs
//! more than decoding one frame. An agent asks for frames one after another
//! from the same few files, so each request leases an opened file from the
//! pool and gives it back when done. A lease is used by one thread at a
//! time; two requests for the same file at once get two decoders.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::AVAssetImageGenerator;
use objc2_core_foundation::CGSize;
use objc2_core_media::CMTime;

use super::decode::generator;
use super::source::Source;
use crate::{MediaError, Result};

/// An opened file is closed after this long unused.
const IDLE_FOR: Duration = Duration::from_secs(30);
/// Most opened files kept unused at once.
const MOST_IDLE: usize = 8;

/// A file with its tracks loaded and a frame generator ready.
pub struct Opened {
    pub source: Source,
    pub generator: Retained<AVAssetImageGenerator>,
    /// Width and height as shown, rotation applied.
    pub display: (f64, f64),
}

// SAFETY: AVFoundation objects may be used from any thread, one thread at
// a time. The pool hands each `Opened` to one lease, and a lease is used by
// the one thread that holds it.
unsafe impl Send for Opened {}

impl Opened {
    fn open(path: &Path) -> Result<Opened> {
        autoreleasepool(|_| {
            let source = Source::open(path)?;
            let display = source.display_size(path)?;
            let generator = generator(&source, CGSize::new(0.0, 0.0), 0.0);
            Ok(Opened {
                source,
                generator,
                display,
            })
        })
    }

    /// Fits decoded frames inside `max` (zero for full size) and accepts
    /// frames within `tolerance` seconds of the asked time.
    pub fn set(&self, max: CGSize, tolerance: f64) {
        let tolerance = unsafe { CMTime::with_seconds(tolerance, self.source.timescale()) };
        unsafe {
            self.generator.setMaximumSize(max);
            self.generator.setRequestedTimeToleranceBefore(tolerance);
            self.generator.setRequestedTimeToleranceAfter(tolerance);
        }
    }
}

/// Size and modification time, so a file changed on disk is opened again.
type Stamp = (u64, Option<SystemTime>);

fn stamp(path: &Path) -> Result<Stamp> {
    let meta = std::fs::metadata(path).map_err(|_| MediaError::Offline(path.to_path_buf()))?;
    if !meta.is_file() {
        return Err(MediaError::Offline(path.to_path_buf()));
    }
    Ok((meta.len(), meta.modified().ok()))
}

struct Idle {
    path: PathBuf,
    stamp: Stamp,
    opened: Opened,
    since: Instant,
}

#[derive(Default)]
pub struct Pool {
    idle: Mutex<Vec<Idle>>,
    sweeping: AtomicBool,
}

impl Pool {
    /// An opened `path`: one left from an earlier request if there is one,
    /// else newly opened.
    pub fn take(&'static self, path: &Path) -> Result<Lease> {
        let stamp = stamp(path)?;
        let found = {
            let mut idle = self.idle.lock().unwrap();
            idle.iter()
                .position(|e| e.path == path && e.stamp == stamp)
                .map(|i| idle.swap_remove(i).opened)
        };
        let opened = match found {
            Some(opened) => opened,
            None => Opened::open(path)?,
        };
        Ok(Lease {
            pool: self,
            path: path.to_path_buf(),
            stamp,
            opened: Some(opened),
        })
    }

    fn give_back(&'static self, path: PathBuf, stamp: Stamp, opened: Opened) {
        let mut idle = self.idle.lock().unwrap();
        idle.push(Idle {
            path,
            stamp,
            opened,
            since: Instant::now(),
        });
        if idle.len() > MOST_IDLE {
            let oldest = (0..idle.len()).min_by_key(|&i| idle[i].since).unwrap_or(0);
            drop_in_pool(idle.swap_remove(oldest));
        }
        drop(idle);
        self.sweep_later();
    }

    /// Closes files unused for `IDLE_FOR`, on a thread that runs while any
    /// are open, so an idle engine holds no decoders.
    fn sweep_later(&'static self) {
        if self.sweeping.swap(true, Ordering::SeqCst) {
            return;
        }
        thread::spawn(move || {
            loop {
                thread::sleep(IDLE_FOR / 3);
                let mut idle = self.idle.lock().unwrap();
                let (stale, kept): (Vec<Idle>, Vec<Idle>) =
                    std::mem::take(&mut *idle).into_iter().partition(|e| e.since.elapsed() >= IDLE_FOR);
                *idle = kept;
                let empty = idle.is_empty();
                if empty {
                    self.sweeping.store(false, Ordering::SeqCst);
                }
                drop(idle);
                stale.into_iter().for_each(drop_in_pool);
                if empty {
                    return;
                }
            }
        });
    }
}

/// Releases AVFoundation objects inside an autorelease pool, since engine
/// threads have none of their own.
fn drop_in_pool(entry: Idle) {
    autoreleasepool(|_| drop(entry));
}

/// An opened file, back to the pool when dropped.
pub struct Lease {
    pool: &'static Pool,
    path: PathBuf,
    stamp: Stamp,
    opened: Option<Opened>,
}

impl Lease {
    /// Drops the opened file instead of keeping it, after an error that may
    /// have left its generator in a bad state.
    pub fn discard(mut self) {
        if let Some(opened) = self.opened.take() {
            autoreleasepool(|_| drop(opened));
        }
    }
}

impl Deref for Lease {
    type Target = Opened;
    fn deref(&self) -> &Opened {
        self.opened.as_ref().expect("a lease holds its file until dropped")
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(opened) = self.opened.take() {
            self.pool
                .give_back(std::mem::take(&mut self.path), self.stamp, opened);
        }
    }
}

/// The one pool for the process.
pub fn pool() -> &'static Pool {
    static POOL: std::sync::OnceLock<Pool> = std::sync::OnceLock::new();
    POOL.get_or_init(Pool::default)
}
