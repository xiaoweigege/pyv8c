//! RFC 8879 certificate messages only. This codec is unrelated to HTTP Content-Encoding.
use brotli::{Allocator, BrotliDecompressStream, BrotliResult, BrotliState, HeapAlloc};
use std::io::{self, ErrorKind, Write};
use wreq::tls::compress::{CertificateCompressionAlgorithm, CertificateCompressor, Codec};

pub(super) static BROTLI: &[&dyn CertificateCompressor] = &[&Brotli];

// Match BoringSSL's SSL_MAX_CERT_LIST_DEFAULT. btls gives us a fixed-size
// writer and checks the exact declared length before handing it to BoringSSL.
const MAX_CERTIFICATE: usize = 100 * 1024;

#[derive(Debug)]
struct Brotli;

impl CertificateCompressor for Brotli {
    fn algorithm(&self) -> CertificateCompressionAlgorithm {
        CertificateCompressionAlgorithm::BROTLI
    }

    fn compress(&self) -> Codec {
        Codec::Pointer(encode)
    }

    fn decompress(&self) -> Codec {
        Codec::Pointer(decode)
    }
}

fn encode(mut input: &[u8], mut output: &mut dyn Write) -> io::Result<()> {
    if input.len() > MAX_CERTIFICATE {
        return Err(ErrorKind::InvalidInput.into());
    }
    let params = brotli::enc::BrotliEncoderParams {
        quality: 4,
        lgwin: 17,
        size_hint: input.len(),
        ..Default::default()
    };
    brotli::BrotliCompress(&mut input, &mut output, &params).map(|_| ())
}

// Reject oversized metablocks before a window allocation. Valid certificate
// data fits a 128 KiB ring plus the decoder's write-ahead space.
struct CertificateBuffer;

impl Allocator<u8> for CertificateBuffer {
    type AllocatedMemory = <HeapAlloc<u8> as Allocator<u8>>::AllocatedMemory;

    fn alloc_cell(&mut self, len: usize) -> Self::AllocatedMemory {
        if len > MAX_CERTIFICATE.next_power_of_two() + 1024 {
            return Default::default();
        }
        HeapAlloc::default().alloc_cell(len)
    }

    fn free_cell(&mut self, _: Self::AllocatedMemory) {}
}

fn decode(input: &[u8], output: &mut dyn Write) -> io::Result<()> {
    let mut state = BrotliState::new_strict(
        CertificateBuffer,
        HeapAlloc::default(),
        HeapAlloc::default(),
    );
    let mut remaining = input.len();
    let mut offset = 0;
    let mut total = 0;
    let mut chunk = [0; 4096];
    loop {
        let mut available = chunk.len();
        let mut written = 0;
        let status = BrotliDecompressStream(
            &mut remaining,
            &mut offset,
            input,
            &mut available,
            &mut written,
            &mut chunk,
            &mut total,
            &mut state,
        );
        // The entire compressed message is already present. A valid stream
        // must end exactly at its boundary, with no trailing bytes.
        match status {
            BrotliResult::ResultSuccess if remaining == 0 && total <= MAX_CERTIFICATE => {
                return output.write_all(&chunk[..written]);
            }
            BrotliResult::NeedsMoreOutput if written > 0 && total <= MAX_CERTIFICATE => {
                output.write_all(&chunk[..written])?;
            }
            _ => return Err(ErrorKind::InvalidData.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_complete_stream_must_fit_the_certificate_buffer() -> io::Result<()> {
        let certificate = vec![0x33; MAX_CERTIFICATE];
        let mut encoded = Vec::new();
        encode(&certificate, &mut encoded)?;
        let mut decoded = vec![0; MAX_CERTIFICATE];
        decode(&encoded, &mut decoded.as_mut_slice())?;
        assert_eq!(decoded, certificate);
        assert!(decode(&encoded, &mut &mut decoded[..MAX_CERTIFICATE - 1]).is_err());
        assert!(decode(&encoded[..encoded.len() - 1], &mut io::sink()).is_err());
        encoded.push(0);
        assert!(decode(&encoded, &mut io::sink()).is_err());
        assert!(decode(&[0xff; 4], &mut io::sink()).is_err());
        Ok(())
    }

    #[test]
    fn oversized_output_is_rejected_even_with_an_unbounded_writer() -> io::Result<()> {
        let oversized = vec![0; MAX_CERTIFICATE + 1];
        let mut encoded = Vec::new();
        brotli::BrotliCompress(&mut oversized.as_slice(), &mut encoded, &Default::default())?;
        let mut decoded = Vec::new();
        assert!(decode(&encoded, &mut decoded).is_err());
        assert!(decoded.len() <= MAX_CERTIFICATE);
        Ok(())
    }
}
