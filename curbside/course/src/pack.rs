//! Game-specific entries stored in each .orr pack.

use anyhow::{Context, Result, ensure};
use orr_pack::{Archive, AssetId, Class, Entry};

use crate::{Course, pavement::RES, track::Track};

/// Identity and expected format of one user asset.
#[derive(Clone, Copy)]
pub struct UserEntry {
    /// Logical archive name.
    pub name: &'static str,
    /// Consumer-defined class number.
    pub class: u16,
    /// Version of the binary layout.
    pub schema: u16,
}

/// Tire contact maps followed by the route signature and course identifier.
pub const CONTACT: UserEntry = UserEntry {
    name: "pavement/contact",
    class: Class::USER_FIRST,
    schema: 3,
};

/// Static paint placements matched to the baked materials.
pub const PAINT: UserEntry = UserEntry {
    name: "pavement/paint",
    class: Class::USER_FIRST + 1,
    schema: 1,
};

impl UserEntry {
    /// Check the class and schema before decoding the single user blob.
    pub fn read(self, archive: &Archive) -> Result<Vec<u8>> {
        let entry = archive.expect(AssetId::from_name(self.name), self.class, self.schema)?;
        blob(archive, entry, 0).with_context(|| format!("reading {}", self.name))
    }
}

/// Read one decompressed archive blob.
pub fn blob(pack: &Archive, entry: &Entry, index: usize) -> Result<Vec<u8>> {
    let b = pack.blobs(entry).get(index).context("missing asset blob")?;
    let mut data = vec![0; b.raw_len as usize];
    pack.read(b, &mut data)?;
    Ok(data)
}

/// Attach the circuit identity to the sampled contact maps.
#[cfg(feature = "bake")]
pub fn encode_contact(course: Course, dir: &std::path::Path) -> Result<Vec<u8>> {
    let mut bytes = crate::pavement::contact_maps(dir)?;
    bytes.extend(Track::signature(course).as_bytes());
    bytes.extend(course.profile().id.as_bytes());
    Ok(bytes)
}

/// Check that the rendered course follows the route used by physics.
pub fn decode_contact(bytes: &[u8]) -> Result<(Course, &[u8])> {
    let size = RES * RES * 2;
    ensure!(bytes.len() > size + 64, "missing course identity");
    let (layers, info) = bytes.split_at(size);
    let course: Course = std::str::from_utf8(&info[64..])?.parse()?;
    ensure!(
        &info[..64] == Track::signature(course).as_bytes(),
        "{course}: stale route. Rebuild with cargo xtask cook --course {course}."
    );
    Ok((course, layers))
}
