//! Análisis rápido: lee el índice NTFS del disco. Necesita administrador y solo lee.
use crate::common::*;
use crate::scan::{aggregate, Item, Lister, ScanResult};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

fn u16_at(b: &[u8], p: usize) -> usize {
    b.get(p..p + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]) as usize)
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    b.get(p..p + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()))
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    b.get(p..p + 8).map_or(0, |x| u64::from_le_bytes(x.try_into().unwrap()))
}
fn byte(b: &[u8], p: usize) -> u8 {
    b.get(p).copied().unwrap_or(0)
}

/// Tramos (inicio, cantidad) en clústeres; None es un hueco.
fn data_runs(raw: &[u8], mut pos: usize) -> Vec<(Option<u64>, u64)> {
    let (mut out, mut lcn) = (vec![], 0i64);
    while byte(raw, pos) != 0 {
        let (a, b) = ((raw[pos] & 15) as usize, (raw[pos] >> 4) as usize);
        if a > 8 || b > 8 || pos + 1 + a + b > raw.len() {
            break;
        }
        let num = |s: &[u8]| s.iter().rev().fold(0u64, |n, x| n << 8 | *x as u64);
        let length = num(&raw[pos + 1..pos + 1 + a]);
        if b > 0 {
            let shift = 64 - 8 * b as u32;
            lcn += ((num(&raw[pos + 1 + a..pos + 1 + a + b]) << shift) as i64) >> shift;
            out.push((u64::try_from(lcn).ok(), length));
        } else {
            out.push((None, length));
        }
        pos += 1 + a + b;
    }
    out
}

/// Restaura el final de cada sector; false si el registro está dañado.
fn fixup(rec: &mut [u8]) -> bool {
    let (off, count) = (u16_at(rec, 4), u16_at(rec, 6));
    if count == 0 || off + 2 * count > rec.len() || (count - 1) * 512 > rec.len() {
        return false;
    }
    let mark = [rec[off], rec[off + 1]];
    for i in 1..count {
        let end = i * 512 - 2;
        if rec[end..end + 2] != mark {
            return false;
        }
        rec[end] = rec[off + 2 * i];
        rec[end + 1] = rec[off + 2 * i + 1];
    }
    true
}

/// (tipo, atributo) de cada atributo del registro.
fn attributes(rec: &[u8]) -> Vec<(u32, &[u8])> {
    let (mut pos, mut out) = (u16_at(rec, 20), vec![]);
    while pos + 24 <= rec.len() {
        let (kind, length) = (u32_at(rec, pos), u32_at(rec, pos + 4) as usize);
        if kind == u32::MAX || length < 24 || pos + length > rec.len() {
            break;
        }
        out.push((kind, &rec[pos..pos + length]));
        pos += length;
    }
    out
}

struct Ntfs {
    f: File,
    cluster: u64,
    rec: usize,
    runs: Vec<(Option<u64>, u64)>,
    size: u64,
}

impl Ntfs {
    fn read(&mut self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        self.f.seek(SeekFrom::Start(at))?;
        let mut buf = vec![0; len];
        let mut done = 0;
        while done < len {
            match self.f.read(&mut buf[done..])? {
                0 => break,
                n => done += n,
            }
        }
        buf.truncate(done);
        Ok(buf)
    }

    fn open(device: &str) -> Res<Ntfs> {
        const BAD: &str = "No se pudo leer el índice del disco.";
        let mut v = Ntfs { f: File::open(device)?, cluster: 0, rec: 0, runs: vec![], size: 0 };
        let boot = v.read(0, 4096)?;
        if boot.get(3..7) != Some(b"NTFS") {
            return Err("El disco no usa NTFS.".into());
        }
        let per = boot[13] as u32;
        v.cluster = u16_at(&boot, 11) as u64 * if per <= 128 { per as u64 } else { 1u64 << (256 - per).min(20) };
        let raw = boot[64] as i8;
        v.rec = if raw > 0 { raw as usize * v.cluster as usize } else { 1usize << (-(raw as i32)).clamp(0, 16) };
        if v.cluster == 0 || !(512..=65536).contains(&v.rec) {
            return Err(BAD.into());
        }
        let mut first = v.read(u64_at(&boot, 48) * v.cluster, v.rec.max(4096))?;
        first.truncate(v.rec);
        if first.get(..4) != Some(b"FILE") || !fixup(&mut first) {
            return Err(BAD.into());
        }
        let mut extra = vec![];
        for (kind, a) in attributes(&first) {
            if kind == 0x80 && a[8] != 0 && a[9] == 0 {
                v.runs = data_runs(a, u16_at(a, 32));
                v.size = u64_at(a, 48);
            } else if kind == 0x20 {
                extra = v.value(a)?;
            }
        }
        // Un índice muy fragmentado reparte su mapa en varios registros.
        let (mut pos, mut parts) = (0, vec![]);
        while pos + 26 <= extra.len() {
            let (kind, length, vcn) = (u32_at(&extra, pos), u16_at(&extra, pos + 4), u64_at(&extra, pos + 8));
            if kind == 0x80 && vcn != 0 {
                parts.push((vcn, u64_at(&extra, pos + 16) & 0xFFFF_FFFF_FFFF));
            }
            if length == 0 {
                break;
            }
            pos += length;
        }
        parts.sort();
        for (vcn, at) in parts {
            let rec = v.record(at)?;
            for (kind, a) in attributes(&rec) {
                if kind == 0x80 && a[8] != 0 && u64_at(a, 16) == vcn {
                    v.runs.extend(data_runs(a, u16_at(a, 32)));
                }
            }
        }
        Ok(v)
    }

    fn value(&mut self, a: &[u8]) -> Res<Vec<u8>> {
        if a[8] == 0 {
            let (length, off) = (u32_at(a, 16) as usize, u16_at(a, 20));
            return Ok(a.get(off..off + length).unwrap_or_default().to_vec());
        }
        let mut out = vec![];
        for (lcn, count) in data_runs(a, u16_at(a, 32)) {
            let lcn = lcn.ok_or("Índice del disco dañado.")?;
            out.extend(self.read(lcn * self.cluster, (count * self.cluster).min(64 * MB) as usize)?);
        }
        out.truncate(u64_at(a, 48) as usize);
        Ok(out)
    }

    fn record(&mut self, index: u64) -> Res<Vec<u8>> {
        let mut want = index * self.rec as u64;
        for (lcn, count) in self.runs.clone() {
            let span = count * self.cluster;
            if want < span {
                let at = lcn.ok_or("Índice del disco dañado.")? * self.cluster + want;
                let skip = (at % 4096) as usize;
                let block = self.read(at - skip as u64, self.rec.max(4096) + 4096)?;
                let mut rec = block.get(skip..skip + self.rec).ok_or("Índice del disco dañado.")?.to_vec();
                return if fixup(&mut rec) { Ok(rec) } else { Err("Índice del disco dañado.".into()) };
            }
            want -= span;
        }
        Err("Índice del disco incompleto.".into())
    }
}

#[derive(Clone, Default)]
struct Entry {
    name: Option<Box<str>>,
    parent: u32,
    size: u64,
    mtime: i64,
    dir: bool,
    skip: bool,
}

struct Index {
    entries: Vec<Entry>,
    kids: HashMap<u32, Vec<u32>>,
}
impl Lister for Index {
    type Node = u32;
    fn list(&mut self, node: &u32) -> Vec<Item<u32>> {
        self.kids.get(node).into_iter().flatten().map(|i| {
            let e = &self.entries[*i as usize];
            Item { name: e.name.as_deref().unwrap_or("").to_string(), dir: e.dir, size: e.size, mtime: e.mtime, child: *i }
        }).collect()
    }
}

pub fn scan(root: &str, device: &str, mut progress: impl FnMut(f64)) -> Res<ScanResult> {
    let mut vol = Ntfs::open(device)?;
    let size = vol.rec;
    let n = (vol.size / size as u64 + 1) as usize;
    if n > u32::MAX as usize {
        return Err("El índice del disco es demasiado grande.".into());
    }
    let mut entries = vec![Entry::default(); n];
    let (mut index, mut left, mut tail) = (0usize, vol.size, Vec::<u8>::new());
    let step = (4 * MB / vol.cluster).max(1);
    for (lcn, count) in vol.runs.clone() {
        let mut done = 0;
        while done < count && left > 0 {
            let take = step.min(count - done);
            let bytes = (take * vol.cluster) as usize;
            let mut chunk = match lcn {
                Some(l) => vol.read((l + done) * vol.cluster, bytes)?,
                None => vec![0; bytes],
            };
            if chunk.is_empty() {
                return Err("El índice del disco terminó antes de lo esperado.".into());
            }
            chunk.truncate(left.min(chunk.len() as u64) as usize);
            left -= chunk.len() as u64;
            done += take;
            tail.extend(chunk);
            let whole = tail.len() / size * size;
            for rec in tail[..whole].chunks_mut(size) {
                let i = index;
                index += 1;
                if i < n && rec[..4] == *b"FILE" && rec[22] & 1 != 0 && fixup(rec) {
                    read_record(rec, i, &mut entries);
                }
            }
            tail.drain(..whole);
            progress(100.0 * index as f64 / n as f64);
        }
    }
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    // 0 a 23 son archivos internos de NTFS.
    for (i, e) in entries.iter().enumerate().skip(24) {
        if e.name.is_some() && !e.skip {
            kids.entry(e.parent).or_default().push(i as u32);
        }
    }
    aggregate(root, &mut Index { entries, kids }, &5)
}

fn read_record(rec: &[u8], i: usize, entries: &mut [Entry]) {
    let owner = match u64_at(rec, 32) & 0xFFFF_FFFF_FFFF { 0 => i, o => o as usize };
    let Some(e) = entries.get_mut(owner) else { return };
    if owner == i {
        e.dir = rec[22] & 2 != 0;
    }
    for (kind, a) in attributes(rec) {
        let at = u16_at(a, 20);
        match kind {
            // 2 = nombre corto de DOS
            0x30 if byte(a, at + 65) != 2 && e.name.is_none() => {
                let raw = a.get(at + 66..at + 66 + 2 * byte(a, at + 64) as usize).unwrap_or_default();
                let text: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                e.name = Some(String::from_utf16_lossy(&text).into());
                e.parent = (u64_at(a, at) & 0xFFFF_FFFF_FFFF) as u32;
            }
            0x80 if a[9] == 0 => {
                if a[8] == 0 {
                    e.size = u32_at(a, 16) as u64;
                } else if u64_at(a, 16) == 0 {
                    e.size = u64_at(a, 48);
                }
            }
            0x10 => {
                e.mtime = (u64_at(a, at + 8) / 10_000_000) as i64 - 11_644_473_600;
                e.mtime = e.mtime.max(0);
                e.skip = u32_at(a, at + 32) & 0x400 != 0;
            }
            _ => {}
        }
    }
}
