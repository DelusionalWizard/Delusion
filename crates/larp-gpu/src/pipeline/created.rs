//! Every pipeline the title creates, kept on disk as the title described
//! it with the containers of its shaders, so that the next start can make
//! the host pipeline of each before the title creates it (`make::listed`).
//!
//! The title creates its whole set while it loads, the same in every run:
//! some 60,000 in its first seconds, before its menu (54,474 vertex and
//! pixel pipelines, its 2,682 compute, 2,829 with a mesh stage), and some
//! 23,500 after the start is pressed, about 23 s before its world's first
//! frame (21,984 of them with a mesh stage: the world's materials); tens
//! more in minutes of play. It never says which of
//! them a place in the world draws with: its own are precompiled, so it
//! creates every permutation and binds what it needs. Compiled anew the
//! second batch takes minutes (3.5 of them on 32 threads) and
//! the title gives it 23 seconds; with this list they are compiled while
//! the menu shows.
//!
//! A record is one creation: its shaders by stage and container hash, then
//! the subobjects of its stream that the graphics state reads
//! (`GraphicsState::read`), as the title passed them, with an input
//! layout's elements and names written out in place of its pointers. A
//! record replayed goes through the same reading as the title's call, so
//! the list outlives a change to how those subobjects are read, and a
//! change to the translator. A subobject type the reading newly takes is
//! not in the records written before: the runs after such a change list
//! those creations again, and the files are then to be deleted for a run
//! to write anew.
//!
//! Three files beside the pipelines' blobs. [`FILE`]: [`TAG`], then each record
//! behind its length. [`SHADERS_FILE`]: the containers the records name.
//! [`QUADS_FILE`]: the keys of the pipelines a draw asked a quad mask
//! variant of, which the title says only at the draw ([`note_quad`]). A
//! run appends what the files lack; creations are told apart by the key a
//! title pipeline has across runs (`make::key_of`: the title's bytes can
//! differ in their padding). The creating thread only puts its record
//! aside ([`note`]); the files are read and written by whoever saves
//! ([`save`]: the blobs' writer, and the end). A run's first save reads one record at a time
//! and works out every record's key, on the saving thread. A file's
//! reading ends at the first record that does not read (one a kill cut
//! short), and the next append writes over it.

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::PCSTR;

use super::Shader;
use super::host::GraphicsState;

const FILE: &str = "created-pipelines.bin";
const TAG: &[u8; 8] = b"VICPSOS1";
/// The containers of the listed creations' shaders, each behind its length.
const SHADERS_FILE: &str = "created-shaders.bin";
const SHADERS_TAG: &[u8; 8] = b"VICPSHD1";
/// The keys of the pipelines a draw asked a quad mask variant of, a line each.
const QUADS_FILE: &str = "quad-pipelines.txt";

pub(super) fn precompile_inputs(dir: &std::path::Path) -> std::io::Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    for name in [FILE, SHADERS_FILE, QUADS_FILE] {
        let path = dir.join(name);
        hash.update(name.as_bytes());
        match std::fs::File::open(path) {
            Ok(file) => {
                hash.update(&[1]);
                let mut contents = blake3::Hasher::new();
                contents.update_reader(file)?;
                hash.update(contents.finalize().as_bytes());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { hash.update(&[0]); }
            Err(e) => return Err(e),
        }
    }
    Ok(hash.finalize())
}

/// The stages a record names, by their number in it.
const STAGES: [&str; 8] = ["vertex", "pixel", "domain", "hull", "geometry", "compute", "amplification", "mesh"];

/// The input layout's subobject type: the one whose data is pointers.
const INPUT_LAYOUT: u32 = 12;

/// One creation, taken down while the title's description is read.
pub(crate) struct Record {
    /// Per shader: its stage's number, then its container hash.
    shaders: Vec<u8>,
    count: u8,
    /// The subobjects of a stream, each as its type, its length and its
    /// data; `None` for a description that is no stream.
    state: Option<Vec<u8>>,
}

impl Record {
    pub(crate) fn new(stream: bool) -> Record {
        Record { shaders: Vec::new(), count: 0, state: stream.then(Vec::new) }
    }

    pub(crate) fn shader(&mut self, s: &Shader) {
        let (Some(stage), Ok(hash)) = (STAGES.iter().position(|&n| n == s.stage), u64::from_str_radix(&s.hash, 16))
        else {
            return;
        };
        self.shaders.push(stage as u8);
        self.shaders.extend_from_slice(&hash.to_le_bytes());
        self.count += 1;
    }

    /// Takes down a subobject the graphics state read.
    ///
    /// # Safety
    /// `at` points at a whole subobject of type `kind`, `size` bytes long.
    pub(crate) unsafe fn subobject(&mut self, kind: u32, at: *const u8, size: usize) {
        let Some(state) = &mut self.state else { return };
        let mut data = Vec::new();
        if kind == INPUT_LAYOUT {
            // SAFETY: an input layout's description lies at +8; its
            // elements and their names are the title's, alive for the call.
            unsafe {
                let layout = at.add(8).cast::<D3D12_INPUT_LAYOUT_DESC>().read_unaligned();
                if layout.pInputElementDescs.is_null() {
                    return;
                }
                let elements = std::slice::from_raw_parts(layout.pInputElementDescs, layout.NumElements as usize);
                data.extend_from_slice(&layout.NumElements.to_le_bytes());
                for e in elements {
                    let name = CStr::from_ptr(e.SemanticName.0.cast()).to_bytes();
                    data.extend_from_slice(&(name.len() as u32).to_le_bytes());
                    data.extend_from_slice(name);
                    for field in [
                        e.SemanticIndex,
                        e.Format.0 as u32,
                        e.InputSlot,
                        e.AlignedByteOffset,
                        e.InputSlotClass.0 as u32,
                        e.InstanceDataStepRate,
                    ] {
                        data.extend_from_slice(&field.to_le_bytes());
                    }
                }
            }
        } else {
            // SAFETY: the caller's subobject; its data begins at +4.
            data.extend_from_slice(unsafe { std::slice::from_raw_parts(at.add(4), size.saturating_sub(4)) });
        }
        state.extend_from_slice(&kind.to_le_bytes());
        state.extend_from_slice(&(data.len() as u32).to_le_bytes());
        state.extend_from_slice(&data);
    }

    fn body(&self) -> Vec<u8> {
        let mut body = vec![self.count];
        body.extend_from_slice(&self.shaders);
        body.push(u8::from(self.state.is_some()));
        body.extend_from_slice(self.state.as_deref().unwrap_or_default());
        body
    }
}

/// This run's creations: their keys and their shaders' hashes, and what
/// of them is not looked up in the files yet (records by key, containers
/// by hash); and the pipelines a draw asked a quad mask variant of.
#[derive(Default)]
struct Noted {
    keys: HashSet<String>,
    fresh: Vec<(String, Vec<u8>)>,
    shaders: HashSet<String>,
    fresh_shaders: Vec<(String, Vec<u8>)>,
    quads: HashSet<String>,
    fresh_quads: Vec<String>,
}

static NOTED: Mutex<Option<Noted>> = Mutex::new(None);

/// The title created the pipeline with `key`, described by `record`, of
/// `shaders`: put aside for the next save, with the containers of its
/// shaders, if this run has not seen the key. Nothing is kept without a
/// cache folder.
pub(crate) fn note(key: &str, record: &Record, shaders: &[Arc<Shader>]) {
    if super::blobs::dir().is_none() {
        return;
    }
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    let noted = noted.get_or_insert_with(Noted::default);
    if noted.keys.insert(key.to_owned()) {
        noted.fresh.push((key.to_owned(), record.body()));
        for s in shaders {
            if noted.shaders.insert(s.hash.clone()) {
                noted.fresh_shaders.push((s.hash.clone(), s.container.clone()));
            }
        }
    }
}

/// The pipelines recent sessions drew with ([`note_drawn`], [`drawn_before`]): one line each,
/// `<sessions ago> <key>`, rewritten at every save. A key not drawn again in
/// [`DRAWN_SESSIONS`] sessions leaves the file.
const DRAWN_FILE: &str = "drawn-pipelines.txt";
pub(crate) const DRAWN_SESSIONS: u32 = 3;

struct Drawn {
    /// The file's keys at the start, by how many sessions ago they were drawn.
    earlier: HashMap<String, u32>,
    /// Drawn in this session.
    now: HashSet<String>,
    /// Drawn in this session since the last save.
    unsaved: bool,
}

static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

fn drawn<T>(f: impl FnOnce(&mut Drawn) -> T) -> T {
    let mut d = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    let d = d.get_or_insert_with(|| {
        let earlier = super::blobs::dir()
            .and_then(|dir| std::fs::read_to_string(dir.join(DRAWN_FILE)).ok())
            .map(|text| parse_drawn(&text))
            .unwrap_or_default();
        Drawn { earlier, now: HashSet::new(), unsaved: false }
    });
    f(d)
}

/// The file's lines as keys by sessions ago (a line that does not read is passed over).
pub(crate) fn parse_drawn(text: &str) -> HashMap<String, u32> {
    text.lines()
        .filter_map(|l| {
            let (age, key) = l.trim().split_once(' ')?;
            Some((key.to_owned(), age.parse().ok()?))
        })
        .filter(|(key, age)| !key.is_empty() && *age < DRAWN_SESSIONS)
        .collect()
}

/// The file's next text: this session's keys at 0, the others one session older, those past
/// [`DRAWN_SESSIONS`] left out; sorted, so the file is the same for the same keys.
pub(crate) fn next_drawn(earlier: &HashMap<String, u32>, now: &HashSet<String>) -> String {
    let mut lines: Vec<(u32, &str)> = now.iter().map(|k| (0, k.as_str())).collect();
    lines.extend(
        earlier
            .iter()
            .filter(|(k, age)| !now.contains(*k) && **age + 1 < DRAWN_SESSIONS)
            .map(|(k, age)| (age + 1, k.as_str())),
    );
    lines.sort_unstable();
    lines.into_iter().map(|(age, k)| format!("{age} {k}\n")).collect()
}

/// Whether a session of the last [`DRAWN_SESSIONS`] drew with the pipeline `key`.
pub(crate) fn drawn_before(key: &str) -> bool {
    drawn(|d| d.earlier.contains_key(key))
}

/// How many pipelines recent sessions drew with.
pub(crate) fn drawn_before_count() -> usize {
    drawn(|d| d.earlier.len())
}

/// A draw or dispatch first asked for the pipeline with `key` in this session.
pub(crate) fn note_drawn(key: &str) {
    if super::blobs::dir().is_none() {
        return;
    }
    drawn(|d| {
        if d.now.insert(key.to_owned()) {
            d.unsaved = true;
        }
    });
}

/// Writes the drawn list if this session drew with a pipeline since the last save.
fn save_drawn(dir: &Path) {
    let text = drawn(|d| {
        if !d.unsaved {
            return None;
        }
        d.unsaved = false;
        Some(next_drawn(&d.earlier, &d.now))
    });
    let Some(text) = text else { return };
    let new = dir.join(format!("{DRAWN_FILE}.new"));
    if let Err(e) = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, dir.join(DRAWN_FILE))) {
        tracing::warn!(error = %e, "pipelines: the list of those drawn with is not saved");
        drawn(|d| d.unsaved = true);
    }
}

/// A draw asked for the quad mask variant of the pipeline with `key`.
pub(crate) fn note_quad(key: &str) {
    if super::blobs::dir().is_none() {
        return;
    }
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    let noted = noted.get_or_insert_with(Noted::default);
    if noted.quads.insert(key.to_owned()) {
        noted.fresh_quads.push(key.to_owned());
    }
}

/// Whether anything waits for a save.
pub(crate) fn waiting() -> bool {
    NOTED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|n| !n.fresh.is_empty() || !n.fresh_shaders.is_empty() || !n.fresh_quads.is_empty())
        || DRAWN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|d| d.unsaved)
}

/// How many pipelines this session drew with.
pub(crate) fn drawn_now_count() -> usize {
    drawn(|d| d.now.len())
}

#[cfg(test)]
mod drawn_tests {
    use super::*;

    #[test]
    fn the_list_ages_and_forgets_after_its_sessions() {
        let earlier = parse_drawn("0 a\n1 b\n2 c\nbad line\n7 d\n");
        // `d` is past the sessions; the bad line is passed over.
        assert_eq!(earlier.len(), 3);
        let now: HashSet<String> = ["a".to_owned(), "e".to_owned()].into_iter().collect();
        // `a` drawn again stays at 0, `e` is new, `b` ages to 2, `c` would be 3 and goes.
        assert_eq!(next_drawn(&earlier, &now), "0 a\n0 e\n2 b\n");
        let earlier = parse_drawn("0 a\n0 e\n");
        let now = HashSet::new();
        assert_eq!(next_drawn(&earlier, &now), "1 a\n1 e\n");
    }
}

/// The files as the saves of this run know them: the keys of the list's
/// records, the hashes of the stored containers, each file's length up to
/// its last whole record, and the pipelines with a quad mask variant.
struct Disk {
    keys: HashSet<String>,
    whole: u64,
    shaders: HashSet<String>,
    shaders_whole: u64,
    quads: HashSet<String>,
}

static DISK: Mutex<Option<Disk>> = Mutex::new(None);

/// Writes `bodies`, each behind its length, at `whole` of the file at
/// `path` (behind `tag` in a new file); the file's length then.
fn append(path: &Path, whole: u64, tag: &[u8; 8], bodies: &[(String, Vec<u8>)]) -> std::io::Result<u64> {
    let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    file.set_len(whole)?;
    file.seek(SeekFrom::Start(whole))?;
    let mut out = BufWriter::new(&mut file);
    let mut end = whole;
    if whole == 0 {
        out.write_all(tag)?;
        end += tag.len() as u64;
    }
    for (_, body) in bodies {
        out.write_all(&(body.len() as u32).to_le_bytes())?;
        out.write_all(body)?;
        end += 4 + body.len() as u64;
    }
    out.flush()?;
    drop(out);
    file.sync_data()?;
    Ok(end)
}

/// Reads complete records without retaining their payloads or duplicating
/// the whole file. A torn record leaves the returned offset at its start.
fn scan(path: &Path, tag: &[u8; 8], mut record: impl FnMut(&[u8]) -> bool) -> io::Result<u64> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    if len < tag.len() as u64 {
        return Ok(0);
    }
    let mut input = BufReader::new(file);
    let mut header = [0; 8];
    input.read_exact(&mut header)?;
    if &header != tag {
        return Ok(0);
    }
    let mut whole = tag.len() as u64;
    let mut body = Vec::new();
    while len - whole >= 4 {
        let mut length = [0; 4];
        input.read_exact(&mut length)?;
        let size = u32::from_le_bytes(length) as usize;
        let end = whole + 4 + size as u64;
        if end > len {
            break;
        }
        body.try_reserve(size.saturating_sub(body.len())).map_err(io::Error::other)?;
        body.resize(size, 0);
        input.read_exact(&mut body)?;
        if !record(&body) {
            break;
        }
        whole = end;
    }
    Ok(whole)
}

/// Appends what was put aside and the files lack: the containers first,
/// so that the list names no shader the store has not. How many creations
/// it wrote and how many the list holds then; `None` with no cache folder
/// or nothing put aside. What a failed write leaves unwritten is put aside
/// again.
pub(crate) fn save() -> Option<std::io::Result<(usize, usize)>> {
    let dir = super::blobs::dir()?;
    save_drawn(&dir);
    // Held over the writes: one save at a time.
    let mut disk = DISK.lock().unwrap_or_else(|e| e.into_inner());
    let (fresh, fresh_shaders, fresh_quads) = {
        let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
        let noted = noted.as_mut()?;
        (
            std::mem::take(&mut noted.fresh),
            std::mem::take(&mut noted.fresh_shaders),
            std::mem::take(&mut noted.fresh_quads),
        )
    };
    if fresh.is_empty() && fresh_shaders.is_empty() && fresh_quads.is_empty() {
        return None;
    }
    let put_back = |new_shaders, new, new_quads: Vec<String>| {
        if let Some(noted) = NOTED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            noted.fresh_shaders.extend::<Vec<_>>(new_shaders);
            noted.fresh.extend::<Vec<_>>(new);
            noted.fresh_quads.extend(new_quads);
        }
    };
    let disk = match disk.as_mut() {
        Some(disk) => disk,
        None => {
            let build_index = || -> io::Result<Disk> {
                let mut keys = HashSet::new();
                let whole = scan(&dir.join(FILE), TAG, |body| {
                    let Some(pipeline) = listed(body) else { return false };
                    keys.insert(pipeline.key());
                    true
                })?;
                let mut shaders = HashSet::new();
                let shaders_whole = scan(&dir.join(SHADERS_FILE), SHADERS_TAG, |body| {
                    shaders.insert(shader_hash(body));
                    true
                })?;
                Ok(Disk { keys, whole, shaders, shaders_whole, quads: quads() })
            };
            match build_index() {
                Ok(index) => disk.insert(index),
                Err(e) => {
                    put_back(fresh_shaders, fresh, fresh_quads);
                    return Some(Err(e));
                }
            }
        }
    };
    let new_shaders: Vec<_> = fresh_shaders.into_iter().filter(|(hash, _)| !disk.shaders.contains(hash)).collect();
    let new: Vec<_> = fresh.into_iter().filter(|(key, _)| !disk.keys.contains(key)).collect();
    let new_quads: Vec<_> = fresh_quads.into_iter().filter(|key| !disk.quads.contains(key)).collect();
    if !new_shaders.is_empty() {
        match append(&dir.join(SHADERS_FILE), disk.shaders_whole, SHADERS_TAG, &new_shaders) {
            Ok(whole) => {
                disk.shaders_whole = whole;
                disk.shaders.extend(new_shaders.into_iter().map(|(hash, _)| hash));
            }
            Err(e) => {
                put_back(new_shaders, new, new_quads);
                return Some(Err(e));
            }
        }
    }
    if !new.is_empty() {
        match append(&dir.join(FILE), disk.whole, TAG, &new) {
            Ok(whole) => disk.whole = whole,
            Err(e) => {
                put_back(Vec::new(), new, new_quads);
                return Some(Err(e));
            }
        }
    }
    let count = new.len();
    disk.keys.extend(new.into_iter().map(|(key, _)| key));
    if !new_quads.is_empty() {
        let written = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(QUADS_FILE)).and_then(|mut file| {
            file.write_all(new_quads.iter().map(|key| format!("{key}\n")).collect::<String>().as_bytes())
        });
        match written {
            Ok(()) => disk.quads.extend(new_quads),
            Err(e) => {
                put_back(Vec::new(), Vec::new(), new_quads);
                return Some(Err(e));
            }
        }
    }
    Some(Ok((count, disk.keys.len())))
}

fn shader_hash(body: &[u8]) -> String {
    blake3::hash(body).to_hex()[..16].to_owned()
}

/// The container of every shader a listed creation names, by its hash.
pub(crate) fn containers(needed: &HashSet<&str>) -> HashMap<String, Vec<u8>> {
    if needed.is_empty() { return HashMap::new(); }
    let Some(dir) = super::blobs::dir() else { return HashMap::new() };
    let mut containers = HashMap::new();
    match scan(&dir.join(SHADERS_FILE), SHADERS_TAG, |body| {
        let hash = shader_hash(body);
        if needed.contains(hash.as_str()) {
            containers.insert(hash, body.to_vec());
        }
        true
    }) {
        Ok(_) => containers,
        Err(_) => HashMap::new(),
    }
}

/// The keys of the pipelines a draw of some run asked a quad mask variant
/// of.
pub(crate) fn quads() -> HashSet<String> {
    let Some(dir) = super::blobs::dir() else { return HashSet::new() };
    let listed = std::fs::read_to_string(dir.join(QUADS_FILE)).unwrap_or_default();
    listed.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

/// One creation read back from the file.
pub(crate) struct Listed {
    /// Stage and container hash, as `Shader` has them.
    pub(crate) shaders: Vec<(&'static str, String)>,
    /// A stream's subobjects, type and data; `None` if it was no stream.
    state: Option<Vec<(u32, Vec<u8>)>>,
}

impl Listed {
    /// The graphics state the title's call made of these subobjects.
    pub(crate) fn graphics(&self) -> Option<Box<GraphicsState>> {
        let mut graphics = Box::new(GraphicsState::default());
        for (kind, data) in self.state.as_ref()? {
            if *kind == INPUT_LAYOUT {
                let Some((names, elements)) = input_layout(data) else { continue };
                let layout =
                    D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: elements.as_ptr(), NumElements: elements.len() as u32 };
                let mut subobject = [0u64; 3];
                subobject[0] = u64::from(*kind);
                // SAFETY: the layout fits at +8 of the 24 bytes; the state
                // copies the elements and their names (`names` and
                // `elements` live until after the call).
                unsafe {
                    subobject.as_mut_ptr().cast::<u8>().add(8).cast::<D3D12_INPUT_LAYOUT_DESC>().write_unaligned(layout);
                    graphics.read(*kind, subobject.as_ptr().cast());
                }
                drop(names);
            } else {
                // The type, then the data as the title had it at +4; the
                // room of the largest subobject, so a short record reads
                // zeros.
                let mut subobject = [0u8; 4 + 336];
                subobject[..4].copy_from_slice(&kind.to_le_bytes());
                let len = data.len().min(336);
                subobject[4..4 + len].copy_from_slice(&data[..len]);
                // SAFETY: a whole subobject of any type the state reads.
                unsafe { graphics.read(*kind, subobject.as_ptr()) };
            }
        }
        Some(graphics)
    }

    /// The key the title pipeline has across runs (`make::key_of`).
    pub(crate) fn key(&self) -> String {
        self.key_for(self.graphics().as_deref())
    }

    pub(super) fn key_for(&self, graphics: Option<&GraphicsState>) -> String {
        super::make::key_of(self.shaders.iter().map(|(stage, hash)| (*stage, hash.as_str())), graphics)
    }
}

/// An input layout's names and elements from a record's data.
fn input_layout(data: &[u8]) -> Option<(Vec<CString>, Vec<D3D12_INPUT_ELEMENT_DESC>)> {
    let mut at = Reader(data);
    let count = at.u32()?;
    let mut names = Vec::new();
    let mut fields = Vec::new();
    for _ in 0..count {
        let len = at.u32()? as usize;
        names.push(CString::new(at.bytes(len)?).ok()?);
        fields.push([at.u32()?, at.u32()?, at.u32()?, at.u32()?, at.u32()?, at.u32()?]);
    }
    let elements = names
        .iter()
        .zip(fields)
        .map(|(name, f)| D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(name.as_ptr().cast()),
            SemanticIndex: f[0],
            Format: DXGI_FORMAT(f[1] as i32),
            InputSlot: f[2],
            AlignedByteOffset: f[3],
            InputSlotClass: D3D12_INPUT_CLASSIFICATION(f[4] as i32),
            InstanceDataStepRate: f[5],
        })
        .collect();
    Some((names, elements))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.bytes(4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.bytes(8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes)
    }
}

/// One record's body.
fn listed(body: &[u8]) -> Option<Listed> {
    let mut at = Reader(body);
    let mut shaders = Vec::new();
    for _ in 0..at.u8()? {
        let stage = *STAGES.get(usize::from(at.u8()?))?;
        shaders.push((stage, format!("{:016x}", at.u64()?)));
    }
    let state = match at.u8()? {
        0 => None,
        _ => {
            let mut state = Vec::new();
            while !at.0.is_empty() {
                let kind = at.u32()?;
                let len = at.u32()? as usize;
                state.push((kind, at.bytes(len)?.to_vec()));
            }
            Some(state)
        }
    };
    Some(Listed { shaders, state })
}

/// Every creation the file holds; empty with no cache folder or no file.
pub(crate) fn list() -> Vec<Listed> {
    let Some(dir) = super::blobs::dir() else { return Vec::new() };
    let mut records = Vec::new();
    match scan(&dir.join(FILE), TAG, |body| {
        let Some(pipeline) = listed(body) else { return false };
        records.push(pipeline);
        true
    }) {
        Ok(_) => records,
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
#[test]
fn streaming_scan_and_append_repair_a_torn_tail() {
    let path = std::env::temp_dir().join(format!("larp-pipeline-stream-{}.bin", std::process::id()));
    let first = vec![1, 2, 3];
    let second = vec![4, 5];
    let initial = append(&path, 0, SHADERS_TAG, &[(String::new(), first.clone())]).unwrap();
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[8, 0, 0, 0, 9]).unwrap();
    let mut records = Vec::new();
    let whole = scan(&path, SHADERS_TAG, |body| { records.push(body.to_vec()); true }).unwrap();
    assert_eq!(whole, initial);
    assert_eq!(records, [first.clone()]);
    let final_size = append(&path, whole, SHADERS_TAG, &[(String::new(), second.clone())]).unwrap();
    records.clear();
    assert_eq!(scan(&path, SHADERS_TAG, |body| { records.push(body.to_vec()); true }).unwrap(), final_size);
    assert_eq!(records, [first, second]);
    std::fs::remove_file(path).unwrap();
}
