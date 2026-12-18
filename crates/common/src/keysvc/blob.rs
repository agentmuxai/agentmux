// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The file the service keeps a user's wrapped Vault key in: a fixed header that says which layers wrap the payload, then
//! the payload as the last layer made it. The header is how the service knows how to open it and how the panel says what
//! protects the key; a file that does not read exactly as this is an error and is never taken for an empty or plain key.

const MAGIC: [u8; 4] = *b"AMKS";
/// The format this build writes and reads.
pub const FORMAT: u8 = 1;
/// The most a wrapped key can hold: far above any real wrapped key, so a damaged length cannot ask for a huge read.
pub const MAX_PAYLOAD: usize = 4096;
const HEADER: usize = 4 + 1 + 1 + 4;

/// The layers that wrap the key, outermost last made. System-scope DPAPI is always one; the TPM is added where there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layers(u8);

impl Layers {
    pub const SYSTEM_DPAPI: Layers = Layers(1);
    pub const SYSTEM_DPAPI_AND_TPM: Layers = Layers(1 | 2);

    pub fn has_tpm(self) -> bool {
        self.0 & 2 != 0
    }

    /// The layers in the order they are taken off: the TPM's first, when there is one, then the system's DPAPI.
    pub fn opening_order(self) -> Vec<Layer> {
        let mut order = Vec::new();
        if self.has_tpm() {
            order.push(Layer::Tpm);
        }
        order.push(Layer::SystemDpapi);
        order
    }

    /// How the panel says what keeps the key.
    pub fn describe(self) -> &'static str {
        if self.has_tpm() {
            "the security chip and Windows"
        } else {
            "Windows"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Tpm,
    SystemDpapi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub layers: Layers,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobError {
    NotOurs,
    Format(u8),
    Layers(u8),
    Empty,
    TooBig(usize),
    Length { says: usize, has: usize },
}

impl std::fmt::Display for BlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlobError::NotOurs => write!(f, "the saved key is not in the key service's format"),
            BlobError::Format(v) => write!(f, "the saved key is in format {v}, which this build does not read"),
            BlobError::Layers(l) => write!(f, "the saved key names protections this build does not know ({l})"),
            BlobError::Empty => write!(f, "the saved key is empty"),
            BlobError::TooBig(n) => write!(f, "the saved key is {n} bytes, more than a key can be"),
            BlobError::Length { says, has } => write!(f, "the saved key says {says} bytes and holds {has}"),
        }
    }
}

impl std::error::Error for BlobError {}

impl Blob {
    pub fn encode(&self) -> Result<Vec<u8>, BlobError> {
        if self.payload.is_empty() {
            return Err(BlobError::Empty);
        }
        if self.payload.len() > MAX_PAYLOAD {
            return Err(BlobError::TooBig(self.payload.len()));
        }
        let mut out = Vec::with_capacity(HEADER + self.payload.len());
        out.extend_from_slice(&MAGIC);
        out.push(FORMAT);
        out.push(self.layers.0);
        out.extend_from_slice(&(self.payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Blob, BlobError> {
        if bytes.len() < HEADER || bytes[..4] != MAGIC {
            return Err(BlobError::NotOurs);
        }
        if bytes[4] != FORMAT {
            return Err(BlobError::Format(bytes[4]));
        }
        let layers = bytes[5];
        if layers & 1 == 0 || layers & !3 != 0 {
            return Err(BlobError::Layers(layers));
        }
        let says = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
        if says == 0 {
            return Err(BlobError::Empty);
        }
        if says > MAX_PAYLOAD {
            return Err(BlobError::TooBig(says));
        }
        let has = bytes.len() - HEADER;
        if says != has {
            return Err(BlobError::Length { says, has });
        }
        Ok(Blob { layers: Layers(layers), payload: bytes[HEADER..].to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(layers: Layers) -> Blob {
        Blob { layers, payload: vec![7, 8, 9, 10] }
    }

    #[test]
    fn a_blob_reads_back_as_written_and_names_its_layers() {
        for layers in [Layers::SYSTEM_DPAPI, Layers::SYSTEM_DPAPI_AND_TPM] {
            let b = blob(layers);
            assert_eq!(Blob::decode(&b.encode().unwrap()).unwrap(), b);
        }
        assert_eq!(Layers::SYSTEM_DPAPI_AND_TPM.opening_order(), vec![Layer::Tpm, Layer::SystemDpapi]);
        assert_eq!(Layers::SYSTEM_DPAPI.opening_order(), vec![Layer::SystemDpapi]);
        assert_eq!(Layers::SYSTEM_DPAPI.describe(), "Windows");
        assert_eq!(Layers::SYSTEM_DPAPI_AND_TPM.describe(), "the security chip and Windows");
    }

    #[test]
    fn a_file_that_is_not_exactly_a_blob_is_an_error_and_never_an_empty_key() {
        let good = blob(Layers::SYSTEM_DPAPI).encode().unwrap();
        assert_eq!(Blob::decode(&[]), Err(BlobError::NotOurs));
        assert_eq!(Blob::decode(b"plain key text"), Err(BlobError::NotOurs));
        let mut other_format = good.clone();
        other_format[4] = 9;
        assert_eq!(Blob::decode(&other_format), Err(BlobError::Format(9)));
        let mut no_layer = good.clone();
        no_layer[5] = 0;
        assert_eq!(Blob::decode(&no_layer), Err(BlobError::Layers(0)));
        let mut unknown_layer = good.clone();
        unknown_layer[5] = 1 | 4;
        assert_eq!(Blob::decode(&unknown_layer), Err(BlobError::Layers(5)));
        let mut cut = good.clone();
        cut.pop();
        assert!(matches!(Blob::decode(&cut), Err(BlobError::Length { .. })));
        let mut extra = good.clone();
        extra.push(0);
        assert!(matches!(Blob::decode(&extra), Err(BlobError::Length { .. })));
        let mut huge = good.clone();
        huge[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(Blob::decode(&huge), Err(BlobError::TooBig(_))));
        let mut zero = good;
        zero[6..10].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(Blob::decode(&zero), Err(BlobError::Empty));
    }

    #[test]
    fn an_empty_or_oversized_payload_is_not_written() {
        assert_eq!(Blob { layers: Layers::SYSTEM_DPAPI, payload: vec![] }.encode(), Err(BlobError::Empty));
        assert!(matches!(Blob { layers: Layers::SYSTEM_DPAPI, payload: vec![0; MAX_PAYLOAD + 1] }.encode(), Err(BlobError::TooBig(_))));
    }
}
