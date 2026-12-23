//! The pictures of the open videos, each decoded on a thread of its own.

use gay_formats::load::load;
use gay_formats::load_media::{Av1, Picture as Decoded, Video};
use gay_plugin::picture::{Opened, Picture, PictureBackend};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};

/// How many decoded pictures a video's thread keeps ready ahead of the time asked for.
const AHEAD: usize = 3;
/// The decoder's threads, for each video.
const THREADS: u32 = 2;

/// Every open video, by id.
#[derive(Default)]
pub struct Player {
    clips: HashMap<String, Clip>,
}

/// What a video's thread is told: start again at packet `at` (a keyframe),
/// and mark what it decodes from then on with `round`.
struct Seek {
    round: u64,
    at: usize,
}

/// What a video's thread sends back.
enum Out {
    Pic(u64, Decoded),
    /// It decoded every packet from the last seek (or failed: the error).
    End(u64, Option<String>),
}

struct Clip {
    video: Arc<Video>,
    seek: Sender<Seek>,
    pics: Receiver<Out>,
    /// The thread's current round: pictures of older ones are dropped.
    round: u64,
    /// The keyframe the round started at.
    start: usize,
    /// The packet of the newest picture taken in this round, if any.
    have: Option<usize>,
    /// That picture, until it is given out.
    pic: Option<Decoded>,
    /// The picture after it, taken but not due yet.
    next: Option<Decoded>,
    /// The round's last picture came.
    ended: bool,
    /// The packet of the picture given out last.
    given: Option<usize>,
    /// The error the thread stopped on, said once.
    error: Option<String>,
}

impl PictureBackend for Player {
    fn open(&mut self, id: &str, bytes: Vec<u8>) -> Result<Opened, String> {
        self.clips.remove(id);
        let video = Arc::new(load::<Video>(&bytes).map_err(|e| e.0)?);
        let opened = Opened { width: video.width, height: video.height, length: video.length, sound: video.sound };
        let (seek_tx, seek_rx) = channel();
        let (pic_tx, pic_rx) = sync_channel(AHEAD);
        let v = Arc::clone(&video);
        std::thread::Builder::new()
            .name(format!("video {id}"))
            .spawn(move || decode(&v, &seek_rx, &pic_tx))
            .map_err(|e| format!("can't start the video's thread: {e}"))?;
        let clip = Clip { video, seek: seek_tx, pics: pic_rx, round: 0, start: 0, have: None, pic: None, next: None, ended: false, given: None, error: None };
        self.clips.insert(id.to_string(), clip);
        Ok(opened)
    }

    fn close(&mut self, id: &str) {
        // Dropping its channels stops the thread.
        self.clips.remove(id);
    }

    fn picture(&mut self, id: &str, time: f64, exact: bool) -> Option<Picture> {
        let clip = self.clips.get_mut(id)?;
        clip.advance(time, exact);
        if let Some(e) = clip.error.take() {
            gay_formats::note!("[video] {id}: {e}");
        }
        let at = clip.have?;
        if clip.given == Some(at) {
            return None;
        }
        let pic = clip.pic.take()?;
        clip.given = Some(at);
        Some(Picture { width: pic.width, height: pic.height, rgba: pic.rgba })
    }
}

impl Clip {
    /// The packet shown at `time`: the last one that starts at or before it.
    fn due(&self, time: f64) -> usize {
        self.video.packets.partition_point(|p| p.time <= time).saturating_sub(1)
    }

    /// The keyframe at or before packet `i`.
    fn key_before(&self, i: usize) -> usize {
        self.video.packets[..=i].iter().rposition(|p| p.key).unwrap_or(0)
    }

    /// Start the thread again at the keyframe before packet `due`.
    fn seek(&mut self, due: usize) {
        self.round += 1;
        let at = self.key_before(due);
        // The thread may be waiting to send: empty the channel so it sees the seek.
        while self.pics.try_recv().is_ok() {}
        let _ = self.seek.send(Seek { round: self.round, at });
        self.start = at;
        (self.have, self.pic, self.next, self.ended) = (None, None, None, false);
    }

    /// Take the pictures up to `time` from the thread.
    fn advance(&mut self, time: f64, exact: bool) {
        let due = self.due(time);
        let behind = due < self.start || self.have.is_some_and(|h| due < h);
        // Far ahead: a keyframe lies between what is decoded and what is due.
        // Before a round's first picture only `exact`, or the first round (a
        // video opened part-way in), seeks again: a slow machine would
        // otherwise seek at every keyframe and show nothing.
        let ahead = match self.have {
            Some(h) => self.key_before(due) > h + 1,
            None => (exact || self.round == 0) && self.key_before(due) > self.start,
        };
        if behind || ahead {
            self.seek(due);
        }
        loop {
            let next = match self.next.take() {
                Some(n) => n,
                None if self.ended => return,
                None => {
                    let waiting = exact && self.have.is_none_or(|h| h < due);
                    let got = if waiting { self.pics.recv().map_err(|_| TryRecvError::Disconnected) } else { self.pics.try_recv() };
                    match got {
                        Ok(Out::Pic(r, p)) if r == self.round => p,
                        Ok(Out::End(r, err)) if r == self.round => {
                            self.ended = true;
                            self.error = err;
                            return;
                        }
                        Ok(_) => continue, // an older round's
                        Err(TryRecvError::Empty) => return,
                        Err(TryRecvError::Disconnected) => {
                            self.ended = true;
                            return;
                        }
                    }
                }
            };
            if next.packet <= due {
                self.have = Some(next.packet);
                self.pic = Some(next);
            } else {
                self.next = Some(next);
                return;
            }
        }
    }
}

/// A video's thread: decode from each seek's keyframe on, a few pictures
/// ahead, until the player goes.
fn decode(video: &Video, seeks: &Receiver<Seek>, out: &SyncSender<Out>) {
    let mut dec = match Av1::new(THREADS) {
        Ok(d) => d,
        Err(e) => {
            let _ = out.send(Out::End(0, Some(e.0)));
            return;
        }
    };
    let (mut round, mut next, mut done) = (0, 0, false);
    let mut pics = Vec::new();
    loop {
        let seek = if done { seeks.recv().map_err(|_| TryRecvError::Disconnected) } else { seeks.try_recv() };
        match seek {
            Ok(s) => {
                (round, next, done) = (s.round, s.at, false);
                dec.flush();
                continue;
            }
            Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => {}
        }
        let result = match video.packets.get(next) {
            Some(p) => dec.decode(next, p, &mut pics),
            None => {
                done = true;
                dec.drain(&mut pics)
            }
        };
        next += 1;
        if let Err(e) = &result {
            done = true;
            pics.clear();
            if out.send(Out::End(round, Some(e.0.clone()))).is_err() {
                return;
            }
            continue;
        }
        for p in pics.drain(..) {
            if out.send(Out::Pic(round, p)).is_err() {
                return;
            }
        }
        if done && out.send(Out::End(round, None)).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
