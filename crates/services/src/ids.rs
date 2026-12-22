//! Random identifiers compatible with Dart's `newId()` (16 lowercase hex chars).

use rand::RngCore as _;

pub(crate) fn new_id() -> String {
    let mut bytes = [0_u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
