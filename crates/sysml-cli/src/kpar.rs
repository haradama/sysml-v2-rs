//! KerML project archives: the `.kpar` of KerML 10.3.
//!
//! "A project interchange file contains a single project serialized as a
//! set of model interchange files, archived using the ZIP format. The
//! archive shall contain a model interchange file for each of the root
//! namespaces in the project ... In addition, the archive shall contain,
//! at its top level, exactly one file named `.project.json` and exactly
//! one file named `.meta.json`."
//!
//! The container is read and written here rather than by a crate for it:
//! an archive of this kind is a list of deflated files and a directory of
//! them at the end, and `flate2` and `crc32fast` -- which the HTTP client
//! already brings in -- are the two parts of that which are not
//! bookkeeping. What is not read is said rather than guessed at: an
//! encrypted archive, one in several parts, and a compression other than
//! deflate. An archive past four gigabytes or sixty-five thousand files
//! (ZIP64) is read and never written.
//!
//! `.meta.json` may carry a `checksum` for "some or all of the model
//! interchange files" (Table 13). One is written for every file, SHA-256
//! as the archives the standard publishes its libraries in state it, and
//! on reading each one stated is worked out again: a file that is not the
//! file its checksum was taken of is refused, and so is a checksum of a
//! file the archive does not hold. SHA-256 is worked out here ([`sha256`],
//! FIPS 180-4) because nothing this workspace depends on computes one; a
//! checksum by another of the algorithms Table 13 note 6 allows is left
//! as it is found, since it cannot be told to be wrong.

use std::io::{Read, Write};

use serde_json::{json, Value as Json};

/// A project archive, read.
pub struct Archive {
    /// `.project.json`: the project's name and version, and the projects
    /// it uses.
    pub project: Json,
    /// `.meta.json`: the index of the project's global scope, when it was
    /// made, and what its model interchange files hold.
    pub meta: Json,
    /// The model interchange files, each by its path in the archive.
    pub members: Vec<(String, Vec<u8>)>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok()
}

fn u64_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?)).ok()
}

/// The first 32 bits of the fractional parts of the cube roots of the
/// first 64 primes (FIPS 180-4, 4.2.2).
const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// The SHA-256 of `bytes`, as the sixty-four lower-case hexadecimal
/// digits a `.meta.json` states it in (FIPS 180-4, 6.2).
pub fn sha256(bytes: &[u8]) -> String {
    // the fractional parts of the square roots of the first eight primes
    let mut hash: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    // the message, a one bit, zeroes to eight bytes short of a block, and
    // the length of the message in bits
    let mut padded = bytes.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend((bytes.len() as u64).wrapping_mul(8).to_be_bytes());
    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (word, four) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes(four.try_into().expect("four bytes"));
        }
        for t in 16..64 {
            let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
            let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
            w[t] = w[t - 16]
                .wrapping_add(s0)
                .wrapping_add(w[t - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for t in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(SHA256_K[t])
                .wrapping_add(w[t]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (sum, working) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *sum = sum.wrapping_add(working);
        }
    }
    hash.iter().map(|word| format!("{word:08x}")).collect()
}

const END_OF_DIRECTORY: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const ZIP64_LOCATOR: [u8; 4] = [0x50, 0x4b, 0x06, 0x07];
const ZIP64_END_OF_DIRECTORY: [u8; 4] = [0x50, 0x4b, 0x06, 0x06];
const DIRECTORY_ENTRY: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL_HEADER: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

/// How many bytes an archive may always inflate to, however small it is.
const INFLATED: usize = 64 << 20;

/// And past that, how many times its own size. The deflated form of a
/// model is a tenth to a thirtieth of it, where a run of one byte, which
/// is what an archive made to fill the memory of whoever reads it holds,
/// is a thousandth.
const INFLATED_TIMES: usize = 100;

/// Every file of a ZIP archive, by its path.
fn unzip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let cut = || "the archive is cut short".to_string();
    // the directory is found from the end, behind a comment of any length
    let end = (0..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&at| bytes[at..].starts_with(&END_OF_DIRECTORY))
        .ok_or("it is not a ZIP archive: no end-of-directory record")?;
    let mut entries = u16_at(bytes, end + 10).ok_or_else(cut)?;
    let mut at = u32_at(bytes, end + 16).ok_or_else(cut)?;
    // ZIP64: a count or an offset that does not fit is all ones, and the
    // record that holds it in full is found through the locator in front
    // of this one
    if entries == 0xffff || at == 0xffff_ffff {
        let damaged = || "its ZIP64 directory is damaged".to_string();
        let locator = end
            .checked_sub(20)
            .filter(|&it| bytes[it..].starts_with(&ZIP64_LOCATOR))
            .ok_or_else(damaged)?;
        let record = u64_at(bytes, locator + 8).ok_or_else(damaged)?;
        if !bytes
            .get(record..)
            .is_some_and(|it| it.starts_with(&ZIP64_END_OF_DIRECTORY))
        {
            return Err(damaged());
        }
        entries = u64_at(bytes, record + 32).ok_or_else(cut)?;
        at = u64_at(bytes, record + 48).ok_or_else(cut)?;
    }
    // what all of it together may come to: the directory may name the
    // same bytes any number of times, so no file is counted by itself
    let most = INFLATED.max(bytes.len().saturating_mul(INFLATED_TIMES));
    let mut held = 0;
    let mut named = std::collections::HashSet::new();
    // no more of them than the bytes there are could hold
    let mut files = Vec::with_capacity(entries.min(bytes.len() / 46));
    for _ in 0..entries {
        if !bytes
            .get(at..)
            .is_some_and(|it| it.starts_with(&DIRECTORY_ENTRY))
        {
            return Err("its directory is damaged".to_string());
        }
        let flags = u16_at(bytes, at + 8).ok_or_else(cut)?;
        let method = u16_at(bytes, at + 10).ok_or_else(cut)?;
        let crc = u32_at(bytes, at + 16).ok_or_else(cut)?;
        let mut packed = u32_at(bytes, at + 20).ok_or_else(cut)?;
        let mut size = u32_at(bytes, at + 24).ok_or_else(cut)?;
        let name_length = u16_at(bytes, at + 28).ok_or_else(cut)?;
        let extra = u16_at(bytes, at + 30).ok_or_else(cut)?;
        let comment = u16_at(bytes, at + 32).ok_or_else(cut)?;
        let mut local = u32_at(bytes, at + 42).ok_or_else(cut)?;
        let name = bytes.get(at + 46..at + 46 + name_length).ok_or_else(cut)?;
        let name = String::from_utf8_lossy(name).into_owned();
        // ZIP64 again: each of the three that is all ones is in the extra
        // field headed 1, in this order, eight bytes each
        let extras = bytes
            .get(at + 46 + name_length..at + 46 + name_length + extra)
            .ok_or_else(cut)?;
        let mut field = 0;
        while let (Some(header), Some(length)) = (u16_at(extras, field), u16_at(extras, field + 2))
        {
            if header == 1 {
                let mut next = field + 4;
                let held = [&mut size, &mut packed, &mut local];
                for value in held.into_iter().filter(|it| **it == 0xffff_ffff) {
                    *value = u64_at(extras, next).ok_or_else(cut)?;
                    next += 8;
                }
            }
            field += 4 + length;
        }
        at += 46 + name_length + extra + comment;
        // a directory is an entry of no content
        if name.ends_with('/') {
            continue;
        }
        if flags & 1 != 0 {
            return Err(format!("`{name}` is encrypted"));
        }
        if !bytes
            .get(local..)
            .is_some_and(|it| it.starts_with(&LOCAL_HEADER))
        {
            return Err(format!("`{name}` is not where the directory says"));
        }
        let start = local
            + 30
            + u16_at(bytes, local + 26).ok_or_else(cut)?
            + u16_at(bytes, local + 28).ok_or_else(cut)?;
        let data = start
            .checked_add(packed)
            .and_then(|end| bytes.get(start..end))
            .ok_or_else(cut)?;
        let content = match method {
            0 => data.to_vec(),
            8 => {
                // what the directory says of the size is a hint and no
                // more: nothing is set aside on its word
                let mut out = Vec::with_capacity(size.min(64 * data.len()));
                let room = u64::try_from(most - held).unwrap_or(u64::MAX);
                flate2::read::DeflateDecoder::new(data)
                    .take(room.saturating_add(1))
                    .read_to_end(&mut out)
                    .map_err(|why| format!("`{name}` does not inflate: {why}"))?;
                out
            }
            other => {
                return Err(format!(
                    "`{name}` is compressed by method {other}, not deflate"
                ))
            }
        };
        held += content.len();
        if held > most {
            return Err(format!(
                "`{name}` inflates to more than is read: an archive of {} bytes may hold \
                 {} MB and no more",
                bytes.len(),
                most >> 20
            ));
        }
        if usize::try_from(crc32fast::hash(&content)).ok() != Some(crc) {
            return Err(format!("`{name}` does not match its checksum"));
        }
        // a path is the file's name in `index` and `checksum`, so two
        // files under one leave it open which of them is meant
        if !named.insert(name.clone()) {
            return Err(format!("it holds more than one `{name}`"));
        }
        files.push((name, content));
    }
    Ok(files)
}

/// The files given, as a ZIP archive: each deflated, dated the first day
/// a ZIP can say -- as the archives the standard publishes are -- so that
/// the same project is the same bytes whenever it is written.
///
/// # Panics
///
/// Past four gigabytes or 65 535 files, which is where ZIP64 begins and
/// nothing here writes.
pub fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, content) in files {
        let mut packed = Vec::new();
        {
            let mut deflate =
                flate2::write::DeflateEncoder::new(&mut packed, flate2::Compression::default());
            deflate.write_all(content).expect("written to memory");
            deflate.finish().expect("written to memory");
        }
        let offset = u32::try_from(out.len()).expect("under four gigabytes");
        // version 2.0, names in UTF-8, deflate, 1980-01-01 00:00
        let mut header = Vec::new();
        header.extend(20u16.to_le_bytes());
        header.extend(0x0800u16.to_le_bytes());
        header.extend(8u16.to_le_bytes());
        header.extend(0u16.to_le_bytes());
        header.extend(0x0021u16.to_le_bytes());
        header.extend(crc32fast::hash(content).to_le_bytes());
        header.extend(u32::try_from(packed.len()).expect("small").to_le_bytes());
        header.extend(u32::try_from(content.len()).expect("small").to_le_bytes());
        header.extend(u16::try_from(name.len()).expect("a path").to_le_bytes());
        header.extend(0u16.to_le_bytes());
        out.extend(LOCAL_HEADER);
        out.extend(&header);
        out.extend(name.as_bytes());
        out.extend(&packed);
        directory.extend(DIRECTORY_ENTRY);
        directory.extend(20u16.to_le_bytes());
        directory.extend(&header);
        // no comment, disk 0, no attributes inside or out
        directory.extend([0u8; 10]);
        directory.extend(offset.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let count = u16::try_from(files.len()).expect("under 65 535 files");
    let at = u32::try_from(out.len()).expect("under four gigabytes");
    let size = u32::try_from(directory.len()).expect("small");
    out.extend(&directory);
    out.extend(END_OF_DIRECTORY);
    out.extend([0u8; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

impl Archive {
    /// Its models in the textual notation, each by its path.
    ///
    /// # Errors
    ///
    /// A model that is not UTF-8, and an archive that holds none in the
    /// notation: one whose models are JSON holds them already built,
    /// which is `import`'s to read.
    pub fn texts(&self) -> Result<Vec<(&str, &str)>, String> {
        let mut texts = Vec::new();
        for (member, content) in &self.members {
            if member.ends_with(".sysml") || member.ends_with(".kerml") {
                let text =
                    std::str::from_utf8(content).map_err(|err| format!("{member}: {err}"))?;
                texts.push((member.as_str(), text));
            }
        }
        if texts.is_empty() {
            return Err(
                "it holds no model in the textual notation; `sysml import` reads an archive \
                 of models in JSON, and with `-o` writes them as the notation"
                    .to_string(),
            );
        }
        Ok(texts)
    }

    /// The models it holds in JSON, by their paths.
    pub fn in_json(&self) -> impl Iterator<Item = &str> {
        self.members
            .iter()
            .map(|(member, _)| member.as_str())
            .filter(|member| member.ends_with(".json"))
    }

    /// Its models in JSON as one document, which is what one is that
    /// holds several root namespaces: an element of one names those of
    /// another by `@id`, so they are read together.
    ///
    /// # Errors
    ///
    /// A model that is not a JSON array, and an archive that holds none
    /// in JSON or holds some in the textual notation beside them.
    pub fn document(&self) -> Result<Vec<u8>, String> {
        let mut document: Vec<Json> = Vec::new();
        let mut any = false;
        for (member, content) in &self.members {
            if member.ends_with(".sysml") || member.ends_with(".kerml") {
                return Err(format!(
                    "`{member}` is in the textual notation, which is not for importing: \
                     `sysml check` and `sysml export` read the archive as it is"
                ));
            }
            // the licence and the pictures a project carries say nothing here
            if !member.ends_with(".json") {
                continue;
            }
            any = true;
            let objects: Vec<Json> =
                serde_json::from_slice(content).map_err(|why| format!("{member}: {why}"))?;
            document.extend(objects);
        }
        match any {
            true => Ok(serde_json::to_vec(&document).expect("JSON of JSON")),
            false => Err("it holds no model in JSON".to_string()),
        }
    }
}

/// Read a project archive.
///
/// # Errors
///
/// What is wrong with it, as one sentence: not a ZIP archive, damaged, or
/// without the one `.project.json` and the one `.meta.json` at its top
/// level that KerML 10.3 requires of it, with what Tables 12 and 13 make
/// mandatory in each.
pub fn read(bytes: &[u8]) -> Result<Archive, String> {
    let mut project = None;
    let mut meta = None;
    let mut members = Vec::new();
    for (name, content) in unzip(bytes)? {
        let slot = match name.as_str() {
            ".project.json" => &mut project,
            ".meta.json" => &mut meta,
            _ => {
                members.push((name, content));
                continue;
            }
        };
        let read: Json = serde_json::from_slice(&content)
            .map_err(|why| format!("its `{name}` is not JSON: {why}"))?;
        if !read.is_object() {
            return Err(format!("its `{name}` is not a JSON object"));
        }
        *slot = Some(read);
    }
    let project = project.ok_or("it holds no `.project.json`, which a project archive must")?;
    let meta = meta.ok_or("it holds no `.meta.json`, which a project archive must")?;
    for required in ["name", "version"] {
        if !project[required].is_string() {
            return Err(format!("its `.project.json` states no `{required}`"));
        }
    }
    check_usage(&project)?;
    check_index(&meta, &members)?;
    if !meta["created"].is_string() {
        return Err("its `.meta.json` states no `created`".to_string());
    }
    verify(&meta, &members)?;
    Ok(Archive {
        project,
        meta,
        members,
    })
}

/// Whether the `usage` of a `.project.json` is what Table 12 has it be:
/// an array of objects, each naming a project under `resource`.
fn check_usage(project: &Json) -> Result<(), String> {
    let used = match &project["usage"] {
        Json::Null => return Ok(()),
        Json::Array(used) => used,
        _ => return Err("the `usage` of its `.project.json` is not a list".to_string()),
    };
    match used.iter().all(|it| it["resource"].is_string()) {
        true => Ok(()),
        false => Err("a `usage` of its `.project.json` states no `resource`".to_string()),
    }
}

/// Whether the `index` of a `.meta.json` is what Table 13 has it be: "a
/// JSON object with a key for each name, whose associated value is the
/// path to the model interchange file containing the root namespace for
/// the named element".
fn check_index(meta: &Json, members: &[(String, Vec<u8>)]) -> Result<(), String> {
    let index = match &meta["index"] {
        Json::Null => return Err("its `.meta.json` states no `index`".to_string()),
        Json::Object(index) => index,
        _ => return Err("the `index` of its `.meta.json` is not an object".to_string()),
    };
    for (name, path) in index {
        let Some(path) = path.as_str() else {
            return Err(format!(
                "the `index` of its `.meta.json` gives `{name}` no path"
            ));
        };
        if !members.iter().any(|(held, _)| held == path) {
            return Err(format!(
                "the `index` of its `.meta.json` has `{name}` in `{path}`, which it does not \
                 hold"
            ));
        }
    }
    Ok(())
}

/// Whether a checksum algorithm is one Table 13 note 6 lists, spelled
/// with the hyphens it has there or without. SHA-512 is not among them,
/// and is let by: the list has the rest of its family.
fn is_algorithm(name: &str) -> bool {
    let plain = name.to_ascii_uppercase().replace('-', "");
    matches!(
        plain.as_str(),
        "SHA1"
            | "SHA224"
            | "SHA256"
            | "SHA384"
            | "SHA512"
            | "SHA3256"
            | "SHA3384"
            | "SHA3512"
            | "BLAKE2B256"
            | "BLAKE2B384"
            | "BLAKE2B512"
            | "BLAKE3"
            | "MD2"
            | "MD4"
            | "MD5"
            | "MD6"
            | "ADLER32"
    )
}

/// Whether every checksum `.meta.json` states is the checksum of the
/// file it is stated of.
///
/// "A dictionary mapping paths to some or all of the model interchange
/// files to a list of one or more objects" with a `value` and an
/// `algorithm` (Table 13). The archives the standard publishes state one
/// object for a path rather than a list of them, so either is read.
///
/// # Errors
///
/// A file that does not have the SHA-256 stated of it, a checksum stated
/// of a file the archive does not hold, and a `checksum` of another shape
/// than the one above, each as one sentence. A checksum by another
/// algorithm of Table 13 than SHA-256 is neither worked out nor refused;
/// one by an algorithm that is not in it is refused.
fn verify(meta: &Json, members: &[(String, Vec<u8>)]) -> Result<(), String> {
    let stated = match meta.get("checksum") {
        None | Some(Json::Null) => return Ok(()),
        Some(Json::Object(stated)) => stated,
        Some(_) => return Err("the `checksum` of its `.meta.json` is not an object".to_string()),
    };
    for (path, sums) in stated {
        let sums = match sums {
            Json::Array(sums) => sums.iter().collect(),
            one => vec![one],
        };
        let Some((_, content)) = members.iter().find(|(name, _)| name == path) else {
            return Err(format!(
                "its `.meta.json` states a checksum of `{path}`, which it does not hold"
            ));
        };
        for sum in sums {
            let (Some(value), Some(algorithm)) = (sum["value"].as_str(), sum["algorithm"].as_str())
            else {
                return Err(format!(
                    "the checksum its `.meta.json` states of `{path}` lacks a `value` or an \
                     `algorithm`"
                ));
            };
            if !is_algorithm(algorithm) {
                return Err(format!(
                    "the checksum its `.meta.json` states of `{path}` is by `{algorithm}`, \
                     which is no algorithm it may be by"
                ));
            }
            // Table 13 note 6 spells it `SHA256`; the hyphen is how some
            // of its neighbours there are spelled
            if !matches!(
                algorithm.to_ascii_uppercase().as_str(),
                "SHA256" | "SHA-256"
            ) {
                continue;
            }
            let found = sha256(content);
            if !found.eq_ignore_ascii_case(value.trim()) {
                return Err(format!(
                    "`{path}` is not the file its checksum was taken of: `.meta.json` states \
                     SHA256 {value}, and the file has {found}"
                ));
            }
        }
    }
    Ok(())
}

/// The standard library projects, by the directory of the release each
/// one's models are in: the IRIs the published archives name one another
/// by in their own `usage` lists.
///
/// Three of the domain libraries are named by none of the others, so
/// theirs follow the one that is: `Quantities-and-Units-Domain-Library`.
pub fn library_project(directory: &str) -> Option<String> {
    let (language, name) = match directory {
        "Kernel Semantic Library" => ("KerML", "Semantic-Library".to_string()),
        "Kernel Data Type Library" => ("KerML", "Data-Type-Library".to_string()),
        "Kernel Function Library" => ("KerML", "Function-Library".to_string()),
        "Systems Library" => ("SysML", "Systems-Library".to_string()),
        "Kernel Libraries" | "Domain Libraries" | "" => return None,
        domain => (
            "SysML",
            format!("{}-Domain-Library", domain.replace(' ', "-")),
        ),
    };
    Some(format!(
        "https://www.omg.org/spec/{language}/20250201/{name}.kpar"
    ))
}

/// The day and time `seconds` after the start of 1970, as ISO 8601 in
/// UTC: `2026-11-25T10:02:00Z`.
pub fn iso8601(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // the civil date of a day count, by the era of 400 years it is in
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = match shifted_month < 10 {
        true => shifted_month + 3,
        false => shifted_month - 9,
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// A project as an archive: its information, its model interchange files,
/// and the metadata that indexes them.
///
/// `documents` are the root namespaces, each with the path it is filed
/// under and the JSON `sysml export` writes for it. The index "cross-
/// references all the non-null shortNames and names of all the top-level
/// elements of the root namespaces of the project to the model
/// interchange file of the root namespace that contains the element"
/// (Table 13 note 1).
///
/// Every model interchange file is given its SHA-256 under `checksum`,
/// one object for a path as the published archives have it.
///
/// Neither `includesDerived` nor `includesImplied` is stated: a document
/// leaves out the derived properties it has no derivation for, and Table
/// 13 lets a file that says neither include "some values ... for some
/// derived properties and not others", with what is implied "recorded by
/// the value of the `isImpliedIncluded` property for each element".
pub fn write(
    name: &str,
    version: &str,
    usage: &[String],
    metamodel: &str,
    created: &str,
    documents: &[(String, Json)],
) -> Vec<u8> {
    let mut index = serde_json::Map::new();
    for (path, document) in documents {
        let objects = document.as_array().map_or(&[][..], Vec::as_slice);
        let members = objects.first().and_then(|it| it["ownedMember"].as_array());
        for member in members.into_iter().flatten() {
            let element = objects.iter().find(|it| it["@id"] == member["@id"]);
            for said in ["name", "shortName"] {
                if let Some(said) = element.and_then(|it| it[said].as_str()) {
                    index
                        .entry(said.to_string())
                        .or_insert_with(|| Json::from(path.as_str()));
                }
            }
        }
    }
    let project = json!({
        "name": name,
        "version": version,
        "usage": usage.iter().map(|it| json!({ "resource": it })).collect::<Vec<_>>(),
    });
    let mut models = Vec::with_capacity(documents.len());
    let mut checksum = serde_json::Map::new();
    for (path, document) in documents {
        let mut written = serde_json::to_vec_pretty(document).expect("JSON of JSON");
        written.push(b'\n');
        checksum.insert(
            path.clone(),
            json!({ "value": sha256(&written), "algorithm": "SHA256" }),
        );
        models.push((path.clone(), written));
    }
    let meta = json!({
        "index": index,
        "created": created,
        "metamodel": metamodel,
        "checksum": checksum,
    });
    let text = |value: &Json| serde_json::to_vec(value).expect("JSON of JSON");
    let mut files = vec![
        (".project.json".to_string(), text(&project)),
        (".meta.json".to_string(), text(&meta)),
    ];
    files.extend(models);
    zip(&files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is written is read back, file for file.
    #[test]
    fn an_archive_written_is_the_archive_read() {
        let document = json!([
            { "@type": "Namespace", "@id": "r", "ownedMember": [{ "@id": "p" }] },
            { "@type": "Package", "@id": "p", "name": "Vehicles", "shortName": "V" },
        ]);
        let bytes = write(
            "Fleet",
            "1.2.0",
            &["https://www.omg.org/spec/SysML/20250201/Systems-Library.kpar".to_string()],
            "https://www.omg.org/spec/SysML/20250201",
            "2026-11-25T00:00:00Z",
            &[("model/Vehicles.json".to_string(), document.clone())],
        );
        let archive = read(&bytes).unwrap();
        assert_eq!(archive.project["name"], "Fleet");
        assert_eq!(archive.project["version"], "1.2.0");
        assert_eq!(
            archive.project["usage"][0]["resource"],
            "https://www.omg.org/spec/SysML/20250201/Systems-Library.kpar"
        );
        // both names of the top-level element lead to its file
        assert_eq!(
            archive.meta["index"],
            json!({ "Vehicles": "model/Vehicles.json", "V": "model/Vehicles.json" })
        );
        assert_eq!(archive.meta["created"], "2026-11-25T00:00:00Z");
        assert!(archive.meta.get("includesDerived").is_none());
        assert_eq!(archive.members.len(), 1);
        assert_eq!(archive.members[0].0, "model/Vehicles.json");
        let member: Json = serde_json::from_slice(&archive.members[0].1).unwrap();
        assert_eq!(member, document);
    }

    /// "Exactly one file named `.project.json` and exactly one file named
    /// `.meta.json`": an archive without either is no project, and one
    /// that is no archive is said to be that.
    #[test]
    fn what_is_not_a_project_archive_is_refused_for_what_it_lacks() {
        let why = read(b"package P;").err().expect("text is no archive");
        assert!(why.contains("not a ZIP archive"), "{why}");
        let only = zip(&[("A.sysml".to_string(), b"package A;".to_vec())]);
        let why = read(&only)
            .err()
            .expect("an archive of a model alone is no project");
        assert!(why.contains(".project.json"), "{why}");
        // a byte of the first file's content, past its header and name:
        // it no longer inflates, or no longer matches its checksum
        let mut damaged = write("P", "1", &[], "m", "c", &[]);
        damaged[30 + ".project.json".len() + 4] ^= 0xff;
        assert!(read(&damaged).is_err());
    }

    /// The examples FIPS 180-4 is published with, and the lengths at
    /// which the padding takes a block of its own.
    #[test]
    fn sha256_is_the_one_the_standard_works_out() {
        assert_eq!(
            sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
                  hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            ),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        assert_eq!(
            sha256(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        // 55 bytes fill a block to the bit with the padding, 56 do not
        assert_eq!(
            sha256(&[b'a'; 55]),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            sha256(&[b'a'; 56]),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
        assert_eq!(
            sha256(&[b'a'; 64]),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
    }

    /// Every model interchange file is written with its checksum, and one
    /// that is not the file the checksum was taken of is refused -- though
    /// the container, whose own CRC is of the file as it now is, has
    /// nothing to say against it.
    #[test]
    fn a_file_that_is_not_the_one_its_checksum_was_taken_of_is_refused() {
        let document = json!([{ "@type": "Namespace", "@id": "r" }]);
        let bytes = write("P", "1", &[], "m", "c", &[("A.json".to_string(), document)]);
        let archive = read(&bytes).unwrap();
        let (path, content) = &archive.members[0];
        assert_eq!(
            archive.meta["checksum"],
            json!({ "A.json": { "value": sha256(content), "algorithm": "SHA256" } })
        );
        assert_eq!(path, "A.json");

        let meta = serde_json::to_vec(&archive.meta).unwrap();
        let project = serde_json::to_vec(&archive.project).unwrap();
        let with = |meta: &[u8], model: &[u8]| {
            zip(&[
                (".project.json".to_string(), project.clone()),
                (".meta.json".to_string(), meta.to_vec()),
                ("A.json".to_string(), model.to_vec()),
            ])
        };
        assert!(read(&with(&meta, content)).is_ok());
        let why = read(&with(&meta, b"[]"))
            .err()
            .expect("another file under the same name");
        assert!(
            why.contains("`A.json` is not the file its checksum was taken of"),
            "{why}"
        );
        assert!(why.contains(&sha256(b"[]")), "{why}");

        // the list Table 13 describes is read as the one object is, an
        // algorithm that is not worked out here is let be, and upper case
        // is the same digits
        let listed = |sums: Json| {
            let meta = json!({ "index": {}, "created": "c", "checksum": { "A.json": sums } });
            read(&with(&serde_json::to_vec(&meta).unwrap(), content))
        };
        let good = sha256(content);
        assert!(listed(json!([{ "value": good.to_uppercase(), "algorithm": "SHA256" }])).is_ok());
        assert!(listed(json!([{ "value": "00", "algorithm": "BLAKE3" }])).is_ok());
        assert!(listed(json!([
            { "value": "00", "algorithm": "MD5" },
            { "value": "00", "algorithm": "SHA256" },
        ]))
        .is_err());
        let why = listed(json!({ "value": good, "algorithm": "FOO" }))
            .err()
            .expect("a checksum by an algorithm there is not");
        assert!(why.contains("by `FOO`"), "{why}");
        let why = listed(json!({ "value": good }))
            .err()
            .expect("a checksum by no algorithm");
        assert!(why.contains("lacks a `value` or an `algorithm`"), "{why}");

        // and a checksum of a file that is not there
        let meta = json!({ "index": {}, "created": "c", "checksum": { "B.json": { "value": good, "algorithm": "SHA256" } } });
        let why = read(&with(&serde_json::to_vec(&meta).unwrap(), content))
            .err()
            .expect("a checksum of nothing");
        assert!(why.contains("`B.json`, which it does not hold"), "{why}");
        let meta = json!({ "index": {}, "created": "c", "checksum": [] });
        let why = read(&with(&serde_json::to_vec(&meta).unwrap(), content))
            .err()
            .expect("a checksum that is a list");
        assert!(why.contains("is not an object"), "{why}");
    }

    /// What Tables 12 and 13 make mandatory, missing or of another shape,
    /// is said -- and so are two files under one path, between which no
    /// `index` can tell.
    #[test]
    fn what_the_tables_make_mandatory_of_a_project_is_held_to() {
        let archive = |project: Json, meta: Json, twice: bool| {
            let mut files = vec![
                (
                    ".project.json".to_string(),
                    project.to_string().into_bytes(),
                ),
                (".meta.json".to_string(), meta.to_string().into_bytes()),
                ("A.json".to_string(), b"[]".to_vec()),
            ];
            if twice {
                files.push(("A.json".to_string(), b"[ ]".to_vec()));
            }
            read(&zip(&files)).err()
        };
        let project = json!({ "name": "P", "version": "1" });
        let meta = json!({ "index": { "A": "A.json" }, "created": "c" });
        assert_eq!(archive(project.clone(), meta.clone(), false), None);
        for (meta, said) in [
            (json!({ "created": "c" }), "states no `index`"),
            (json!({ "index": [], "created": "c" }), "is not an object"),
            (json!({ "index": { "A": 1 }, "created": "c" }), "no path"),
            (
                json!({ "index": { "A": "B.json" }, "created": "c" }),
                "`A` in `B.json`, which it does not hold",
            ),
            (json!({ "index": {} }), "states no `created`"),
        ] {
            let why = archive(project.clone(), meta, false).expect(said);
            assert!(why.contains(said), "{why}");
        }
        for (usage, said) in [
            (json!("Systems-Library"), "is not a list"),
            (json!(["Systems-Library"]), "states no `resource`"),
        ] {
            let project = json!({ "name": "P", "version": "1", "usage": usage });
            let why = archive(project, meta.clone(), false).expect(said);
            assert!(why.contains(said), "{why}");
        }
        let why = archive(project, meta, true).expect("two files under one path");
        assert!(why.contains("more than one `A.json`"), "{why}");
    }

    /// The least an archive has to be, with whatever else it holds.
    fn least(others: &[(&str, &[u8])]) -> Vec<u8> {
        let least: [(&str, &[u8]); 2] = [
            (".project.json", br#"{"name":"P","version":"1"}"#),
            (".meta.json", br#"{"index":{},"created":"c"}"#),
        ];
        let files: Vec<(String, Vec<u8>)> = others
            .iter()
            .chain(&least)
            .map(|(name, content)| (name.to_string(), content.to_vec()))
            .collect();
        zip(&files)
    }

    #[test]
    fn an_archive_is_damaged_encrypted_or_packed_another_way() {
        let whole = least(&[("A.json", b"[]")]);
        assert!(read(&whole).is_ok());
        let directory = (0..whole.len())
            .find(|&at| whole[at..].starts_with(&DIRECTORY_ENTRY))
            .unwrap();
        // each byte of the first entry of its directory, and what it is
        // that byte's being another says of the archive
        for (byte, value, says) in [
            (0, 0, "its directory is damaged"),
            (8, 1, "`A.json` is encrypted"),
            (10, 99, "`A.json` is compressed by method 99, not deflate"),
            (42, 1, "`A.json` is not where the directory says"),
        ] {
            let mut damaged = whole.clone();
            damaged[directory + byte] = value;
            let why = read(&damaged).err().expect("a damaged archive");
            assert!(why.contains(says), "{why}");
        }
    }

    #[test]
    fn a_project_states_its_name_in_an_object() {
        let with = |project: &[u8]| {
            let meta: &[u8] = br#"{"index":{},"created":"c"}"#;
            read(&zip(&[
                (".project.json".to_string(), project.to_vec()),
                (".meta.json".to_string(), meta.to_vec()),
            ]))
            .err()
            .expect("a project that is none")
        };
        assert!(with(b"[]").contains("is not a JSON object"));
        assert!(with(br#"{"name":"P"}"#).contains("states no `version`"));
    }

    #[test]
    fn what_an_archive_holds_beside_its_model_is_passed_over() {
        let archive = read(&least(&[
            ("pictures/", b""),
            ("LICENSE", b"as you like"),
            ("A.json", b"[]"),
        ]))
        .unwrap();
        assert_eq!(archive.members.len(), 2);
        assert_eq!(archive.document().unwrap(), b"[]");
        let why = read(&least(&[("LICENSE", b"as you like")]))
            .unwrap()
            .document()
            .unwrap_err();
        assert_eq!(why, "it holds no model in JSON");
    }

    /// An archive that inflates to far more than it is stops being read
    /// where it passes what a model could be.
    #[test]
    fn an_archive_made_to_fill_the_memory_is_refused() {
        let zeroes = vec![0u8; INFLATED + 1];
        let bytes = zip(&[("A.json".to_string(), zeroes)]);
        assert!(bytes.len() < INFLATED / INFLATED_TIMES);
        let why = read(&bytes).err().expect("sixty-four megabytes of nothing");
        assert!(
            why.contains("`A.json` inflates to more than is read"),
            "{why}"
        );
    }

    /// An archive whose directory is written the ZIP64 way -- the count,
    /// the sizes and the offsets all ones, and the true ones in the
    /// records for them -- is read as any other.
    #[test]
    fn a_zip64_archive_is_read() {
        let files: [(&str, &[u8]); 3] = [
            (".project.json", br#"{"name":"P","version":"1"}"#),
            (".meta.json", br#"{"index":{},"created":"c"}"#),
            ("A.kerml", b"package A;"),
        ];
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, content) in files {
            let offset = out.len() as u64;
            let name_length = u16::try_from(name.len()).unwrap().to_le_bytes();
            // stored, sizes in the ZIP64 extra field of each header
            let mut extra = Vec::new();
            extra.extend(1u16.to_le_bytes());
            extra.extend(16u16.to_le_bytes());
            extra.extend((content.len() as u64).to_le_bytes());
            extra.extend((content.len() as u64).to_le_bytes());
            let mut header = Vec::new();
            header.extend(45u16.to_le_bytes());
            header.extend(0x0800u16.to_le_bytes());
            header.extend([0u8; 6]);
            header.extend(crc32fast::hash(content).to_le_bytes());
            header.extend([0xffu8; 8]);
            header.extend(name_length);
            out.extend(LOCAL_HEADER);
            out.extend(&header);
            out.extend(u16::try_from(extra.len()).unwrap().to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(&extra);
            out.extend(content);
            // and in the directory the offset as well, behind an extra
            // field of another kind that is stepped over
            let mut extra = vec![0x55, 0x54, 1, 0, 0];
            extra.extend(1u16.to_le_bytes());
            extra.extend(24u16.to_le_bytes());
            extra.extend((content.len() as u64).to_le_bytes());
            extra.extend((content.len() as u64).to_le_bytes());
            extra.extend(offset.to_le_bytes());
            directory.extend(DIRECTORY_ENTRY);
            directory.extend(45u16.to_le_bytes());
            directory.extend(&header);
            directory.extend(u16::try_from(extra.len()).unwrap().to_le_bytes());
            directory.extend([0u8; 10]);
            directory.extend([0xffu8; 4]);
            directory.extend(name.as_bytes());
            directory.extend(&extra);
        }
        let at = out.len() as u64;
        out.extend(&directory);
        let record = out.len() as u64;
        out.extend(ZIP64_END_OF_DIRECTORY);
        out.extend(44u64.to_le_bytes());
        out.extend([45, 0, 45, 0]);
        out.extend([0u8; 8]);
        out.extend(3u64.to_le_bytes());
        out.extend(3u64.to_le_bytes());
        out.extend((directory.len() as u64).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend(ZIP64_LOCATOR);
        out.extend([0u8; 4]);
        out.extend(record.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(END_OF_DIRECTORY);
        out.extend([0u8; 4]);
        out.extend([0xffu8; 12]);
        out.extend([0u8; 2]);

        let archive = read(&out).unwrap();
        assert_eq!(archive.project["name"], "P");
        assert_eq!(
            archive.members,
            vec![("A.kerml".to_string(), b"package A;".to_vec())]
        );
        // without the locator the all-ones are all there is to go on
        let mut lost = out.clone();
        let locator = lost.len() - 22 - 20;
        lost[locator] = 0;
        let why = read(&lost)
            .err()
            .expect("a ZIP64 archive without its locator");
        assert!(why.contains("ZIP64 directory is damaged"), "{why}");
        // and neither is a locator that leads elsewhere
        let mut lost = out.clone();
        lost[locator + 8] ^= 1;
        let why = read(&lost)
            .err()
            .expect("a ZIP64 archive whose locator is wrong");
        assert!(why.contains("ZIP64 directory is damaged"), "{why}");
    }

    #[test]
    fn a_time_is_said_as_iso_8601() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601(1_795_601_045), "2026-11-25T10:04:05Z");
    }

    #[test]
    fn a_library_directory_names_the_project_it_is_published_as() {
        assert_eq!(
            library_project("Kernel Semantic Library").as_deref(),
            Some("https://www.omg.org/spec/KerML/20250201/Semantic-Library.kpar")
        );
        assert_eq!(
            library_project("Quantities and Units").as_deref(),
            Some(
                "https://www.omg.org/spec/SysML/20250201/Quantities-and-Units-Domain-Library.kpar"
            )
        );
        assert_eq!(library_project("Domain Libraries"), None);
    }
}
